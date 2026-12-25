use super::playback::PreviewMode;
use super::*;

#[derive(Clone, Copy)]
pub(super) enum Icon {
    First,
    Back,
    Play,
    Pause,
    Forward,
    Last,
    Repeat,
    Volume,
    Muted,
    Safe,
    Camera,
    Fullscreen,
    More,
    Cursor,
    Snap,
    Grid,
    Trash,
    Layers,
    Undo,
    Redo,
    Scissors,
    Settings,
    Eye,
    EyeOff,
    Chevron(bool),
    CheckBox(bool),
    Group,
    Clear,
    Align(usize, usize),
}

impl Icon {
    // Each path uses a 16×16 view box so the icons stay sharp at any DPI.
    fn paths(self) -> &'static [&'static [(f32, f32)]] {
        match self {
            Self::Eye | Self::EyeOff | Self::Align(..) | Self::More => &[],
            Self::Chevron(true) => &[&[(6., 4.), (10., 8.), (6., 12.)]],
            Self::Chevron(false) => &[&[(4., 6.), (8., 10.), (12., 6.)]],
            Self::CheckBox(false) => &[&[(3., 3.), (13., 3.), (13., 13.), (3., 13.), (3., 3.)]],
            Self::CheckBox(true) => &[
                &[(3., 3.), (13., 3.), (13., 13.), (3., 13.), (3., 3.)],
                &[(5., 8.), (7., 10.), (11., 6.)],
            ],
            Self::Group => &[
                &[(5., 2.), (14., 2.), (14., 11.)],
                &[(2., 5.), (11., 5.), (11., 14.), (2., 14.), (2., 5.)],
            ],
            Self::Clear => &[&[(4., 4.), (12., 12.)], &[(12., 4.), (4., 12.)]],
            Self::First => &[
                &[(3., 3.), (3., 13.)],
                &[(12., 3.), (5., 8.), (12., 13.), (12., 3.)],
            ],
            Self::Back => &[
                &[(5., 3.), (5., 13.)],
                &[(12., 3.), (5., 8.), (12., 13.), (12., 3.)],
            ],
            Self::Play => &[&[(5., 2.), (13., 8.), (5., 14.), (5., 2.)]],
            Self::Pause => &[&[(5., 3.), (5., 13.)], &[(11., 3.), (11., 13.)]],
            Self::Forward => &[
                &[(11., 3.), (11., 13.)],
                &[(4., 3.), (11., 8.), (4., 13.), (4., 3.)],
            ],
            Self::Last => &[
                &[(13., 3.), (13., 13.)],
                &[(4., 3.), (11., 8.), (4., 13.), (4., 3.)],
            ],
            Self::Repeat => &[
                &[(2., 8.), (2., 4.), (13., 4.)],
                &[(10., 1.), (13., 4.), (10., 7.)],
                &[(14., 8.), (14., 12.), (3., 12.)],
                &[(6., 9.), (3., 12.), (6., 15.)],
            ],
            Self::Volume | Self::Muted => &[&[
                (2., 6.),
                (5., 6.),
                (8., 3.),
                (8., 13.),
                (5., 10.),
                (2., 10.),
                (2., 6.),
            ]],
            Self::Safe => &[&[
                (8., 2.),
                (13., 4.),
                (13., 9.),
                (11., 12.),
                (8., 14.),
                (5., 12.),
                (3., 9.),
                (3., 4.),
                (8., 2.),
            ]],
            Self::Camera => &[&[
                (1., 5.),
                (5., 5.),
                (6., 3.),
                (10., 3.),
                (11., 5.),
                (15., 5.),
                (15., 13.),
                (1., 13.),
                (1., 5.),
            ]],
            Self::Fullscreen => &[
                &[(2., 6.), (2., 2.), (6., 2.)],
                &[(10., 2.), (14., 2.), (14., 6.)],
                &[(14., 10.), (14., 14.), (10., 14.)],
                &[(6., 14.), (2., 14.), (2., 10.)],
            ],
            Self::Cursor => &[&[(3., 2.), (12., 9.), (8., 10.), (6., 14.), (3., 2.)]],
            Self::Snap => &[&[
                (2., 9.),
                (8., 3.),
                (12., 3.),
                (14., 5.),
                (14., 9.),
                (8., 15.),
                (5., 12.),
                (11., 6.),
                (10., 5.),
                (4., 11.),
                (2., 9.),
            ]],
            Self::Grid => &[
                &[(2., 2.), (14., 2.), (14., 14.), (2., 14.), (2., 2.)],
                &[(2., 6.), (14., 6.)],
                &[(2., 10.), (14., 10.)],
                &[(6., 2.), (6., 14.)],
                &[(10., 2.), (10., 14.)],
            ],
            Self::Trash => &[
                &[(2., 4.), (14., 4.)],
                &[(6., 4.), (6., 2.), (10., 2.), (10., 4.)],
                &[(4., 4.), (5., 14.), (11., 14.), (12., 4.)],
            ],
            Self::Layers => &[
                &[(1., 5.), (8., 1.), (15., 5.), (8., 9.), (1., 5.)],
                &[(1., 8.), (8., 12.), (15., 8.)],
                &[(1., 11.), (8., 15.), (15., 11.)],
            ],
            Self::Undo | Self::Redo => &[
                &[(6., 2.), (2., 6.), (6., 10.)],
                &[(2., 6.), (10., 6.), (13., 8.), (14., 11.), (14., 14.)],
            ],
            Self::Scissors => &[&[(5., 6.), (14., 13.)], &[(5., 10.), (14., 3.)]],
            Self::Settings => &[
                &[(2., 4.), (14., 4.)],
                &[(2., 8.), (14., 8.)],
                &[(2., 12.), (14., 12.)],
                &[(5., 2.), (5., 6.)],
                &[(10., 6.), (10., 10.)],
                &[(6., 10.), (6., 14.)],
            ],
        }
    }
}

fn paint_icon(painter: &e::Painter, rect: Rect, icon: Icon, color: C, stroke_width: f32) {
    let stroke = Stroke::new(stroke_width, color);
    let origin = rect.center() - vec2(7., 7.);
    let point = |x, y| {
        origin
            + vec2(
                if matches!(icon, Icon::Redo) {
                    16. - x
                } else {
                    x
                },
                y,
            ) * 0.875
    };
    for path in icon.paths() {
        painter.add(e::Shape::line(
            path.iter().map(|&(x, y)| point(x, y)).collect(),
            stroke,
        ));
    }
    match icon {
        Icon::Eye | Icon::EyeOff => {
            paint_eye(painter, rect.center(), color, matches!(icon, Icon::Eye));
        }
        Icon::Align(axis, mode) => {
            let point = |x, y| if axis == 0 { point(x, y) } else { point(y, x) };
            let line = |x1, y1, x2, y2| {
                painter.line_segment([point(x1, y1), point(x2, y2)], stroke);
            };
            if mode == 3 {
                for x in [3., 8., 13.] {
                    line(x, 2., x, 14.);
                }
                line(5., 6., 6., 6.);
                line(10., 10., 11., 10.);
            } else {
                let x = [3., 8., 13.][mode];
                line(x, 2., x, 14.);
                for (y, width) in [(5., 8.), (11., 5.)] {
                    let left = [x, x - width * 0.5, x - width][mode];
                    line(left, y, left + width, y);
                }
            }
        }
        Icon::Volume => {
            painter.add(e::Shape::line(
                vec![point(10., 5.), point(12., 8.), point(10., 11.)],
                stroke,
            ));
            painter.add(e::Shape::line(
                vec![point(12., 3.), point(15., 8.), point(12., 13.)],
                stroke,
            ));
        }
        Icon::Muted => {
            painter.line_segment([point(11., 6.), point(15., 10.)], stroke);
            painter.line_segment([point(15., 6.), point(11., 10.)], stroke);
        }
        Icon::Scissors => {
            painter.circle_stroke(point(3.5, 4.5), 1.7, stroke);
            painter.circle_stroke(point(3.5, 11.5), 1.7, stroke);
        }
        Icon::Camera => {
            painter.circle_stroke(point(8., 9.), 2., stroke);
        }
        Icon::More => {
            for x in [4., 8., 12.] {
                painter.circle_filled(point(x, 8.), 1.25, color);
            }
        }
        _ => {}
    }
}

pub(super) fn icon(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    active: bool,
    primary: bool,
) -> e::Response {
    let side = if primary { 30. } else { 24. };
    let (rect, response) = ui.allocate_exact_size(vec2(side, side), Sense::click());
    response.widget_info(|| e::WidgetInfo::labeled(e::Role::Button, ui.is_enabled(), label));
    let fill = if primary {
        C::from_rgb(171, 190, 255)
    } else if active {
        C::from_rgb(31, 49, 97)
    } else {
        appearance::LINE
    };
    if primary || active || response.hovered() || response.has_focus() {
        ui.painter()
            .rect_filled(rect, if primary { 15. } else { 5. }, fill);
    }
    let color = if primary {
        INK
    } else if active {
        C::from_rgb(171, 190, 255)
    } else {
        appearance::MUTED
    };
    paint_icon(
        ui.painter(),
        rect,
        icon,
        if ui.is_enabled() {
            color
        } else {
            color.gamma_multiply(0.4)
        },
        1.25,
    );
    response.on_hover_text(label)
}

// Source: the supplied SVG Repo eye-alt.svg and eye-slash-alt.svg, viewBox 0 0 24 24.
fn paint_eye(painter: &e::Painter, center: Pos2, color: C, visible: bool) {
    let point = |(x, y)| center + vec2(x - 12., y - 12.) * 0.68;
    let stroke = Stroke::new(1.36, color);
    let curves: &[[(f32, f32); 4]] = if visible {
        &[
            [(3.0, 14.0), (3.0, 9.02944), (7.02944, 5.0), (12.0, 5.0)],
            [(12.0, 5.0), (16.9706, 5.0), (21.0, 9.02944), (21.0, 14.0)],
            [(17.0, 14.0), (17.0, 16.7614), (14.7614, 19.0), (12.0, 19.0)],
            [(12.0, 19.0), (9.23858, 19.0), (7.0, 16.7614), (7.0, 14.0)],
            [(7.0, 14.0), (7.0, 11.2386), (9.23858, 9.0), (12.0, 9.0)],
            [(12.0, 9.0), (14.7614, 9.0), (17.0, 11.2386), (17.0, 14.0)],
        ]
    } else {
        &[
            [
                (9.60997, 9.60714),
                (8.05503, 10.4549),
                (7.0, 12.1043),
                (7.0, 14.0),
            ],
            [(7.0, 14.0), (7.0, 16.7614), (9.23858, 19.0), (12.0, 19.0)],
            [
                (12.0, 19.0),
                (13.8966, 19.0),
                (15.5466, 17.944),
                (16.3941, 16.3878),
            ],
            [(21.0, 14.0), (21.0, 9.02944), (16.9706, 5.0), (12.0, 5.0)],
            [
                (12.0, 5.0),
                (11.5582, 5.0),
                (11.1238, 5.03184),
                (10.699, 5.09334),
            ],
            [
                (3.0, 14.0),
                (3.0, 11.0069),
                (4.46104, 8.35513),
                (6.70883, 6.71886),
            ],
        ]
    };
    for curve in curves {
        painter.add(e::epaint::CubicBezierShape::from_points_stroke(
            curve.map(point),
            false,
            C::TRANSPARENT,
            stroke,
        ));
    }
    if !visible {
        painter.line_segment([(3., 3.), (21., 21.)].map(point), stroke);
    }
}

pub(super) struct PreviewControls {
    pub(super) speed: f32,
    pub(super) gain: f32,
    pub(super) muted: bool,
    pub(super) audio_gain: Arc<AtomicU32>,
    pub(super) looping: bool,
    pub(super) safe_area: bool,
}

impl Default for PreviewControls {
    fn default() -> Self {
        Self {
            speed: 1.,
            gain: 1.,
            muted: false,
            audio_gain: Arc::new(AtomicU32::new(1_f32.to_bits())),
            looping: false,
            safe_area: false,
        }
    }
}

pub(super) fn frame_index(ms: f32, fps: f32) -> u64 {
    (f64::from(ms) * f64::from(fps) / 1000. + 0.0001).floor() as u64
}

pub(super) fn timecode(ms: f32, fps: f32) -> String {
    let frame = frame_index(ms, fps);
    let nominal = fps.ceil() as u64;
    let sec = frame / nominal;
    format!(
        "{:02}:{:02}:{:02}:{:02}",
        sec / 3600,
        sec / 60 % 60,
        sec % 60,
        frame % nominal
    )
}

const PLAYER_GAP: f32 = 2.0;
const PLAYER_SIDE_GAP: f32 = 4.0;
const PLAYER_BUTTON_SIZE: f32 = 28.0;
const PLAYER_PLAY_SIZE: f32 = 32.0;
const PLAYER_SPEED_WIDTH: f32 = 44.0;
const PLAYER_VOLUME_LABEL_WIDTH: f32 = 28.0;
const PLAYER_VOLUME_WIDTH: f32 = 76.0;
const PLAYER_INFO_HEIGHT: f32 = 18.0;
const PLAYER_CONTROLS_HEIGHT: f32 = 36.0;
const PLAYER_ROW_GAP: f32 = 4.0;
const PLAYER_RESOLUTION_MIN_WIDTH: f32 = 348.0;
const PLAYER_MENU_SLIDER_WIDTH: f32 = 140.0;
const PLAYER_CENTER_FIVE_WIDTH: f32 =
    4.0 * PLAYER_BUTTON_SIZE + PLAYER_PLAY_SIZE + 4.0 * PLAYER_GAP;
const PLAYER_CENTER_THREE_WIDTH: f32 =
    2.0 * PLAYER_BUTTON_SIZE + PLAYER_PLAY_SIZE + 2.0 * PLAYER_GAP;
const PLAYER_WIDE_LEFT_WIDTH: f32 = PLAYER_SPEED_WIDTH
    + 2.0 * PLAYER_BUTTON_SIZE
    + PLAYER_VOLUME_LABEL_WIDTH
    + PLAYER_VOLUME_WIDTH
    + 4.0 * PLAYER_GAP;
const PLAYER_WIDE_RIGHT_WIDTH: f32 = 3.0 * PLAYER_BUTTON_SIZE + 2.0 * PLAYER_GAP;
const PLAYER_COMPACT_LEFT_WIDTH: f32 = PLAYER_SPEED_WIDTH + PLAYER_BUTTON_SIZE + PLAYER_GAP;
const PLAYER_COMPACT_RIGHT_WIDTH: f32 = 2.0 * PLAYER_BUTTON_SIZE + PLAYER_GAP;
const PLAYER_NARROW_MORE_WIDTH: f32 = PLAYER_BUTTON_SIZE;
const PLAYER_NARROW_FULLSCREEN_WIDTH: f32 = 2.0 * PLAYER_BUTTON_SIZE + PLAYER_GAP;

const fn widest(a: f32, b: f32) -> f32 {
    if a > b { a } else { b }
}

const PLAYER_WIDE_THRESHOLD: f32 = 2.0
    * (widest(PLAYER_WIDE_LEFT_WIDTH, PLAYER_WIDE_RIGHT_WIDTH)
        + PLAYER_CENTER_FIVE_WIDTH * 0.5
        + PLAYER_SIDE_GAP);
const PLAYER_COMPACT_THRESHOLD: f32 = 2.0
    * (widest(PLAYER_COMPACT_LEFT_WIDTH, PLAYER_COMPACT_RIGHT_WIDTH)
        + PLAYER_CENTER_FIVE_WIDTH * 0.5
        + PLAYER_SIDE_GAP);
const PLAYER_NARROW_STEPS_THRESHOLD: f32 =
    2.0 * (PLAYER_NARROW_MORE_WIDTH + PLAYER_CENTER_THREE_WIDTH * 0.5 + PLAYER_SIDE_GAP);
const PLAYER_NARROW_FULLSCREEN_THRESHOLD: f32 =
    2.0 * (PLAYER_NARROW_FULLSCREEN_WIDTH + PLAYER_CENTER_THREE_WIDTH * 0.5 + PLAYER_SIDE_GAP);
const PLAYER_NARROW_MIN_WIDTH: f32 =
    2.0 * (PLAYER_NARROW_MORE_WIDTH + PLAYER_PLAY_SIZE * 0.5 + PLAYER_SIDE_GAP);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlayerToolbarMode {
    Wide,
    Compact,
    Narrow,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct PlayerToolbarLayout {
    mode: PlayerToolbarMode,
    show_resolution: bool,
    show_narrow_steps: bool,
    show_narrow_fullscreen: bool,
    left: Rect,
    center: Rect,
    right: Rect,
}

fn player_toolbar_layout(width: f32) -> PlayerToolbarLayout {
    let width = if width.is_finite() {
        width.max(0.0)
    } else {
        0.0
    };
    let show_resolution = width >= PLAYER_RESOLUTION_MIN_WIDTH;
    let mode = if width >= PLAYER_WIDE_THRESHOLD {
        PlayerToolbarMode::Wide
    } else if width >= PLAYER_COMPACT_THRESHOLD {
        PlayerToolbarMode::Compact
    } else {
        PlayerToolbarMode::Narrow
    };
    let (left_width, center_width, right_width, show_narrow_steps, show_narrow_fullscreen) =
        match mode {
            PlayerToolbarMode::Wide => (
                PLAYER_WIDE_LEFT_WIDTH,
                PLAYER_CENTER_FIVE_WIDTH,
                PLAYER_WIDE_RIGHT_WIDTH,
                true,
                false,
            ),
            PlayerToolbarMode::Compact => (
                PLAYER_COMPACT_LEFT_WIDTH,
                PLAYER_CENTER_FIVE_WIDTH,
                PLAYER_COMPACT_RIGHT_WIDTH,
                true,
                false,
            ),
            PlayerToolbarMode::Narrow => {
                let show_steps = width >= PLAYER_NARROW_STEPS_THRESHOLD;
                let show_fullscreen = width >= PLAYER_NARROW_FULLSCREEN_THRESHOLD;
                (
                    0.0,
                    if show_steps {
                        PLAYER_CENTER_THREE_WIDTH
                    } else {
                        PLAYER_PLAY_SIZE
                    },
                    if show_fullscreen {
                        PLAYER_NARROW_FULLSCREEN_WIDTH
                    } else {
                        PLAYER_NARROW_MORE_WIDTH
                    },
                    show_steps,
                    show_fullscreen,
                )
            }
        };
    let height = PLAYER_CONTROLS_HEIGHT;
    let row = |x: f32, width: f32| Rect::from_min_size(pos2(x, 0.0), vec2(width.max(0.0), height));
    let (left, center, right) = if mode == PlayerToolbarMode::Narrow
        && width < PLAYER_NARROW_MIN_WIDTH
    {
        let play_width = PLAYER_PLAY_SIZE.min(width);
        let more_width = PLAYER_BUTTON_SIZE.min((width - play_width - PLAYER_SIDE_GAP).max(0.0));
        (
            row(0.0, 0.0),
            row(0.0, play_width),
            row(width - more_width, more_width),
        )
    } else {
        let center_width = center_width.min(width);
        let left_width = left_width.min(width);
        let right_width = right_width.min(width);
        let center_left = ((width - center_width) * 0.5).max(0.0);
        (
            row(0.0, left_width),
            row(center_left, center_width),
            row(width - right_width, right_width),
        )
    };
    PlayerToolbarLayout {
        mode,
        show_resolution,
        show_narrow_steps,
        show_narrow_fullscreen,
        left,
        center,
        right,
    }
}

fn player_icon(ui: &mut Ui, icon: Icon, label: &str, active: bool, primary: bool) -> e::Response {
    let side = if primary {
        PLAYER_PLAY_SIZE
    } else {
        PLAYER_BUTTON_SIZE
    };
    let (rect, response) = ui.allocate_exact_size(vec2(side, side), Sense::click());
    response.widget_info(|| e::WidgetInfo::labeled(e::Role::Button, ui.is_enabled(), label));
    let hovered = response.hovered() || response.has_focus();
    let fill = if primary {
        Some(appearance::ACCENT)
    } else if active {
        Some(ui.visuals().selection.bg_fill)
    } else if hovered {
        Some(C::from_rgb(57, 62, 71))
    } else {
        None
    };
    if let Some(fill) = fill {
        let radius = if primary { side * 0.5 } else { 5.0 };
        ui.painter().rect_filled(rect, radius, fill);
    }
    let mut color = if primary {
        INK
    } else if active {
        appearance::ACCENT
    } else {
        appearance::MUTED
    };
    if !ui.is_enabled() {
        color = color.gamma_multiply(0.4);
    }
    paint_icon(ui.painter(), rect, icon, color, 1.25);
    if response.has_focus() && !primary {
        ui.painter().rect_stroke(
            rect,
            5.0,
            Stroke::new(1.0, appearance::ACCENT),
            e::StrokeKind::Inside,
        );
    }
    response.on_hover_text(label)
}

fn player_text_button(ui: &mut Ui, text: &str, label: &str) -> e::Response {
    let (rect, response) =
        ui.allocate_exact_size(vec2(PLAYER_SPEED_WIDTH, PLAYER_BUTTON_SIZE), Sense::click());
    response.widget_info(|| e::WidgetInfo::labeled(e::Role::Button, ui.is_enabled(), label));
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 5.0, C::from_rgb(57, 62, 71));
    }
    let mut color = ui.visuals().text_color();
    if !ui.is_enabled() {
        color = color.gamma_multiply(0.4);
    }
    ui.painter().text(
        rect.center(),
        e::Align2::CENTER_CENTER,
        text,
        e::FontId::proportional(12.0),
        color,
    );
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            5.0,
            Stroke::new(1.0, appearance::ACCENT),
            e::StrokeKind::Inside,
        );
    }
    response.on_hover_text(label)
}

fn player_label(ui: &mut Ui, text: &str, width: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, PLAYER_BUTTON_SIZE), Sense::hover());
    ui.painter().text(
        rect.center(),
        e::Align2::CENTER_CENTER,
        text,
        e::FontId::proportional(12.0),
        appearance::MUTED,
    );
}

fn player_timecode(
    ui: &mut Ui,
    ms: f32,
    duration: f32,
    fps: f32,
    status: &mut String,
    jump: &mut bool,
) {
    let current = timecode(ms, fps);
    let text = format!("{current} / {}", timecode(duration, fps));
    let frame = e::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .stroke(Stroke::new(1., appearance::LINE))
        .corner_radius(4.)
        .inner_margin(e::Margin::symmetric(5, 3))
        .show(ui, |ui| {
            ui.add(
                e::Label::new(R::new(text).monospace().size(10.).color(appearance::ACCENT))
                    .sense(Sense::hover()),
            );
        });
    let id = ui.scope_id().with("player_timecode");
    let response = ui
        .interact(frame.response.rect, id, Sense::click())
        .on_hover_cursor(e::CursorIcon::PointingHand)
        .on_hover_text("单击复制时间码 · 双击跳转 · 右键更多");
    if response.double_clicked() {
        *jump = true;
    } else if response.clicked() {
        *status = format!("已复制时间码 {current}");
        ui.ctx().copy_text(current);
    }
    // Keep the position at menu opening even if playback continues.
    if response.secondary_clicked() {
        ui.data_mut(|data| data.insert_temp(id, (ms, fps)));
    }
    response.context_menu(|ui| {
        if ui.button("跳转到帧…").clicked() {
            *jump = true;
            ui.close();
        }
        let (at, rate) = ui
            .data(|data| data.get_temp::<(f32, f32)>(id))
            .unwrap_or((ms, fps));
        for (label, value) in [
            ("时间码", timecode(at, rate)),
            ("帧号（从 0 开始）", frame_index(at, rate).to_string()),
            ("毫秒数", format!("{at:.0}")),
        ] {
            if ui.button(format!("复制{label}  {value}")).clicked() {
                *status = format!("已复制{label} {value}");
                ui.ctx().copy_text(value);
                ui.close();
            }
        }
    });
}

fn player_volume_slider(ui: &mut Ui, player: &mut PreviewControls, width: f32) -> bool {
    ui.spacing_mut().slider_width = width;
    let changed = ui
        .add(
            e::Slider::new(&mut player.gain, 0.0..=1.0)
                .show_value(false)
                .trailing_fill(true)
                .handle_shape(e::style::HandleShape::Circle),
        )
        .on_hover_text("预览音量")
        .changed();
    if changed {
        player.muted = false;
    }
    changed
}

fn player_menu_item(ui: &mut Ui, label: impl Into<e::WidgetText>, selected: bool) -> bool {
    let mut button = e::Button::new(label.into());
    if selected {
        button = button.selected(true);
    }
    ui.add(button).clicked()
}

fn player_toggle_fullscreen(ui: &Ui, fullscreen: bool) {
    ui.ctx()
        .send_viewport_cmd(e::ViewportCommand::Fullscreen(!fullscreen));
}

impl Studio {
    fn seek_frame(&mut self, direction: i32, fps: f32, end: f32) {
        self.stop();
        self.setup = false;
        let frame = f64::from(self.time) * f64::from(fps) / 1000.;
        let frame = if direction < 0 {
            (frame - 0.0001).ceil() - 1.
        } else {
            (frame + 0.0001).floor() + 1.
        };
        self.time = ((frame * 1000. / f64::from(fps)) as f32).clamp(0., end);
    }

    fn player_first_frame(&mut self) {
        self.stop();
        self.time = 0.;
        self.setup = false;
    }

    fn player_last_frame(&mut self, last: f32) {
        self.stop();
        self.time = last;
        self.setup = false;
    }

    fn player_step_frame(&mut self, direction: i32, fps: f32, last: f32) {
        self.seek_frame(direction, fps, last);
    }

    fn player_toggle_play(&mut self) -> Result<()> {
        self.playback()
    }

    fn player_cycle_speed(&mut self) -> Result<()> {
        let next = match self.player.speed {
            0.5 => 1.,
            1. => 1.5,
            1.5 => 2.,
            _ => 0.5,
        };
        self.set_preview_speed(next)
    }
    fn set_preview_speed(&mut self, next: f32) -> Result<()> {
        let resume = self.playing_mode();
        let once = self.edit.once.clone();
        self.stop();
        self.player.speed = next;
        if let Some(mode) = resume {
            self.begin_playback(mode, false)?;
            self.edit.once = once;
        }
        Ok(())
    }

    fn player_toggle_loop(&mut self) -> Result<()> {
        if self.tools.range.enabled {
            self.stop();
            self.tools.range.enabled = false;
        }
        self.player.looping = !self.player.looping;
        if self.playing_mode() == Some(PreviewMode::Audio) && self.edit.once.is_none() {
            self.stop();
            self.begin_playback(PreviewMode::Audio, false)?;
        }
        Ok(())
    }

    fn player_toggle_mute(&mut self) {
        self.player.muted = !self.player.muted;
    }

    fn player_toggle_safe(&mut self) {
        self.player.safe_area = !self.player.safe_area;
    }

    fn player_take_frame(&mut self) -> Result<()> {
        self.save_frame()
    }

    fn player_mute_icon(&self) -> Icon {
        if self.player.muted || self.player.gain == 0. {
            Icon::Muted
        } else {
            Icon::Volume
        }
    }

    fn player_apply_gain(&self) {
        self.player.audio_gain.store(
            if self.player.muted {
                0_f32
            } else {
                self.player.gain
            }
            .to_bits(),
            Ordering::Relaxed,
        );
    }

    fn player_controls_left(&mut self, ui: &mut Ui, mode: PlayerToolbarMode) -> Result<()> {
        match mode {
            PlayerToolbarMode::Wide => {
                if player_text_button(ui, &format!("{}×", self.player.speed), "切换播放速度")
                    .clicked()
                {
                    self.player_cycle_speed()?;
                }
                if player_icon(ui, Icon::Repeat, "循环播放本集", self.player.looping, false)
                    .clicked()
                {
                    self.player_toggle_loop()?;
                }
                if player_icon(
                    ui,
                    self.player_mute_icon(),
                    "静音 / 恢复预览音量",
                    self.player.muted,
                    false,
                )
                .clicked()
                {
                    self.player_toggle_mute();
                }
                player_label(ui, "音量", PLAYER_VOLUME_LABEL_WIDTH);
                player_volume_slider(ui, &mut self.player, PLAYER_VOLUME_WIDTH);
            }
            PlayerToolbarMode::Compact => {
                if player_text_button(ui, &format!("{}×", self.player.speed), "切换播放速度")
                    .clicked()
                {
                    self.player_cycle_speed()?;
                }
                if player_icon(
                    ui,
                    self.player_mute_icon(),
                    "静音 / 恢复预览音量",
                    self.player.muted,
                    false,
                )
                .clicked()
                {
                    self.player_toggle_mute();
                }
            }
            PlayerToolbarMode::Narrow => {}
        }
        Ok(())
    }

    fn player_controls_center(
        &mut self,
        ui: &mut Ui,
        layout: PlayerToolbarLayout,
        fps: f32,
        last: f32,
    ) -> Result<()> {
        let play_icon = if self.preview_active() {
            Icon::Pause
        } else {
            Icon::Play
        };
        let play_label = if self.preview_preparing() {
            "取消预览准备 · Space"
        } else if self.preview_active() {
            "暂停 · Space"
        } else {
            "从播放头播放本集 · Space"
        };
        match layout.mode {
            PlayerToolbarMode::Wide | PlayerToolbarMode::Compact => {
                if player_icon(ui, Icon::First, "跳到场景首帧", false, false).clicked() {
                    self.player_first_frame();
                }
                if player_icon(ui, Icon::Back, "后退一帧", false, false).clicked() {
                    self.player_step_frame(-1, fps, last);
                }
                if player_icon(ui, play_icon, play_label, false, true).clicked() {
                    self.player_toggle_play()?;
                }
                if player_icon(ui, Icon::Forward, "前进一帧", false, false).clicked() {
                    self.player_step_frame(1, fps, last);
                }
                if player_icon(ui, Icon::Last, "跳到场景末帧", false, false).clicked() {
                    self.player_last_frame(last);
                }
            }
            PlayerToolbarMode::Narrow => {
                if layout.show_narrow_steps
                    && player_icon(ui, Icon::Back, "后退一帧", false, false).clicked()
                {
                    self.player_step_frame(-1, fps, last);
                }
                if player_icon(ui, play_icon, play_label, false, true).clicked() {
                    self.player_toggle_play()?;
                }
                if layout.show_narrow_steps
                    && player_icon(ui, Icon::Forward, "前进一帧", false, false).clicked()
                {
                    self.player_step_frame(1, fps, last);
                }
            }
        }
        Ok(())
    }

    fn player_controls_right(
        &mut self,
        ui: &mut Ui,
        layout: PlayerToolbarLayout,
        fps: f32,
        last: f32,
        fullscreen: bool,
    ) -> Result<()> {
        match layout.mode {
            PlayerToolbarMode::Wide => {
                if player_icon(ui, Icon::Safe, "显示安全框", self.player.safe_area, false).clicked()
                {
                    self.player_toggle_safe();
                }
                if player_icon(ui, Icon::Camera, "保存当前画帧为 PNG", false, false).clicked()
                {
                    self.player_take_frame()?;
                }
                if player_icon(ui, Icon::Fullscreen, "全屏 / 退出全屏", fullscreen, false).clicked()
                {
                    player_toggle_fullscreen(ui, fullscreen);
                }
            }
            PlayerToolbarMode::Compact => {
                if player_icon(ui, Icon::Fullscreen, "全屏 / 退出全屏", fullscreen, false).clicked()
                {
                    player_toggle_fullscreen(ui, fullscreen);
                }
                self.player_more_menu(ui, layout, fps, last, fullscreen)?;
            }
            PlayerToolbarMode::Narrow => {
                if layout.show_narrow_fullscreen
                    && player_icon(ui, Icon::Fullscreen, "全屏 / 退出全屏", fullscreen, false)
                        .clicked()
                {
                    player_toggle_fullscreen(ui, fullscreen);
                }
                self.player_more_menu(ui, layout, fps, last, fullscreen)?;
            }
        }
        Ok(())
    }

    fn player_more_menu(
        &mut self,
        ui: &mut Ui,
        layout: PlayerToolbarLayout,
        fps: f32,
        last: f32,
        fullscreen: bool,
    ) -> Result<()> {
        let response = player_icon(ui, Icon::More, "更多播放设置", false, false);
        let popup_id = ui.make_persistent_id("player_more_popup");
        if let Some(inner) = e::Popup::menu(&response)
            .id(popup_id)
            .show(|ui| -> Result<()> {
                ui.set_min_width(190.);
                ui.spacing_mut().item_spacing.y = 4.;
                self.preview_menu_items(ui)?;
                ui.separator();
                match layout.mode {
                    PlayerToolbarMode::Wide => {}
                    PlayerToolbarMode::Compact => {
                        if player_menu_item(ui, "循环播放本集", self.player.looping) {
                            self.player_toggle_loop()?;
                            ui.close();
                        }
                        ui.separator();
                        ui.label(R::new("预览音量").small().weak());
                        player_volume_slider(ui, &mut self.player, PLAYER_MENU_SLIDER_WIDTH);
                        ui.separator();
                        if player_menu_item(ui, "显示安全框", self.player.safe_area) {
                            self.player_toggle_safe();
                            ui.close();
                        }
                        if player_menu_item(ui, "保存当前画帧为 PNG", false) {
                            self.player_take_frame()?;
                            ui.close();
                        }
                    }
                    PlayerToolbarMode::Narrow => {
                        if player_menu_item(ui, "跳到场景首帧", false) {
                            self.player_first_frame();
                            ui.close();
                        }
                        if player_menu_item(ui, "跳到场景末帧", false) {
                            self.player_last_frame(last);
                            ui.close();
                        }
                        if !layout.show_narrow_steps {
                            if player_menu_item(ui, "后退一帧", false) {
                                self.player_step_frame(-1, fps, last);
                                ui.close();
                            }
                            if player_menu_item(ui, "前进一帧", false) {
                                self.player_step_frame(1, fps, last);
                                ui.close();
                            }
                        }
                        if player_menu_item(ui, "循环播放本集", self.player.looping) {
                            self.player_toggle_loop()?;
                            ui.close();
                        }
                        if player_menu_item(ui, format!("播放速度：{}×", self.player.speed), false)
                        {
                            self.player_cycle_speed()?;
                            ui.close();
                        }
                        ui.separator();
                        ui.label(R::new("预览音量").small().weak());
                        player_volume_slider(ui, &mut self.player, PLAYER_MENU_SLIDER_WIDTH);
                        if player_menu_item(ui, "静音 / 恢复预览音量", self.player.muted) {
                            self.player_toggle_mute();
                            ui.close();
                        }
                        ui.separator();
                        if player_menu_item(ui, "显示安全框", self.player.safe_area) {
                            self.player_toggle_safe();
                            ui.close();
                        }
                        if player_menu_item(ui, "保存当前画帧为 PNG", false) {
                            self.player_take_frame()?;
                            ui.close();
                        }
                        if !layout.show_narrow_fullscreen
                            && player_menu_item(
                                ui,
                                if fullscreen { "退出全屏" } else { "全屏" },
                                fullscreen,
                            )
                        {
                            player_toggle_fullscreen(ui, fullscreen);
                            ui.close();
                        }
                    }
                }
                Ok(())
            })
        {
            inner.inner?;
        }
        Ok(())
    }

    fn preview_menu_items(&mut self, ui: &mut Ui) -> Result<()> {
        let quick = self.playing_mode() == Some(PreviewMode::Quick);
        if player_menu_item(ui, "快速预览（静音）", quick) {
            self.quick_preview()?;
            ui.ctx().request_repaint();
            ui.close();
        }
        if player_menu_item(ui, "从本集开头播放", false) {
            self.play_episode_from_start()?;
            ui.close();
        }
        Ok(())
    }

    pub(super) fn control_menu(&mut self, ui: &mut Ui) -> Result<()> {
        if self.doc.scene().is_null() {
            ui.disable();
        }
        use super::menu::{check_item, mark};
        super::commands::Command::Play.menu(self, ui)?;
        self.preview_menu_items(ui)?;
        if ui.button((mark(false), "只播放本场")).clicked() {
            self.play_once(false)?;
            ui.close();
        }
        if ui
            .add_enabled(
                !self.doc.scene()["script"][self.doc.block].is_null(),
                e::Button::new((mark(false), "只播放选中片段")),
            )
            .clicked()
        {
            self.play_once(true)?;
            ui.close();
        }
        ui.menu_button((mark(self.edit.record.is_some()), "动作录制"), |ui| {
            self.record_menu(ui)
        });
        if ui.button((mark(false), "从本场开头连续播放")).clicked() {
            self.player_first_frame();
            self.tools.range.enabled = false;
            self.playback()?;
            ui.close();
        }
        ui.menu_button((mark(false), "播放速度"), |ui| -> Result<()> {
            for speed in [0.5, 1., 1.5, 2.] {
                if check_item(ui, &format!("{speed}×"), self.player.speed == speed) {
                    self.set_preview_speed(speed)?;
                    ui.close();
                }
            }
            Ok(())
        })
        .inner
        .transpose()?;
        ui.menu_button((mark(false), "预览音量"), |ui| {
            if player_volume_slider(ui, &mut self.player, 140.) {
                self.player.muted = false;
                self.player_apply_gain();
            }
        });
        let fps = n(&self.doc.p["meta"], "fps", 25.).clamp(1., 120.);
        let last = if self.doc.scene().is_null() {
            0.
        } else {
            last_frame_time(length(self.doc.scene()), fps)
        };
        ui.separator();
        for (label, step) in [
            ("转到首帧", -2),
            ("上一帧", -1),
            ("下一帧", 1),
            ("转到末帧", 2),
        ] {
            if ui.button((super::menu::mark(false), label)).clicked() {
                ui.close();
                match step {
                    -2 => self.player_first_frame(),
                    2 => self.player_last_frame(last),
                    _ => self.player_step_frame(step, fps, last),
                }
            }
        }
        ui.separator();
        let count = arr(&self.doc.p["episodes"][self.doc.ep], "scenes").len();
        for (label, dir) in [("上一场景", -1), ("下一场景", 1)] {
            let target = self.doc.sc.checked_add_signed(dir).filter(|&s| s < count);
            if ui
                .add_enabled(target.is_some(), e::Button::new((mark(false), label)))
                .clicked()
            {
                self.stop();
                self.doc.select(self.doc.ep, target.unwrap());
                self.reset();
                ui.close();
            }
        }
        let mut prev = None;
        let mut next = None;
        let mut start = 0.;
        for (i, b) in arr(self.doc.scene(), "script").iter().enumerate() {
            if start < self.time - 0.01 {
                prev = Some((i, start));
            } else if start > self.time + 0.01 {
                next = Some((i, start));
                break;
            }
            start += duration(b);
        }
        for (label, target) in [("上一片段起点", prev), ("下一片段起点", next)] {
            if ui
                .add_enabled(target.is_some(), e::Button::new((mark(false), label)))
                .clicked()
                && let Some((index, time)) = target
            {
                self.stop();
                self.setup = false;
                self.time = time;
                self.doc.block = index;
                ui.close();
            }
        }
        ui.separator();
        self.range_menu(ui);
        if super::menu::check_item(ui, "循环播放本集", self.player.looping) {
            self.player_toggle_loop()?;
        }
        if super::menu::check_item(ui, "静音", self.player.muted) {
            self.player_toggle_mute();
        }
        Ok(())
    }
    pub(super) fn safe_area_menu(&mut self, ui: &mut Ui) {
        if super::menu::check_item(ui, "安全框", self.player.safe_area) {
            self.player_toggle_safe();
        }
    }
    pub(super) fn player_tools(&mut self, ui: &mut Ui) -> Result<()> {
        let (fps, resolution) = {
            let meta = &self.doc.p["meta"];
            let fps = n(meta, "fps", 25.).clamp(1., 120.);
            let res = &meta["resolution"];
            (
                fps,
                format!(
                    "{:.0}×{:.0} · {fps} fps",
                    n(res, "w", 1920.),
                    n(res, "h", 1080.)
                ),
            )
        };
        self.jump_window(ui, fps);
        let duration = length(self.doc.scene());
        let last = last_frame_time(duration, fps);
        let width = ui.available_width().max(0.);
        let layout = player_toolbar_layout(width);
        let fullscreen = ui.input(|input| input.viewport().fullscreen.unwrap_or(false));
        ui.spacing_mut().item_spacing = vec2(0., 0.);
        let content_height = PLAYER_INFO_HEIGHT + PLAYER_ROW_GAP + PLAYER_CONTROLS_HEIGHT;
        let top_pad = ((ui.available_height() - content_height) * 0.5).max(0.);
        ui.add_space(top_pad);
        let (info_rect, _) =
            ui.allocate_exact_size(vec2(width, PLAYER_INFO_HEIGHT), Sense::hover());
        {
            let mut info_ui = ui.new_child(
                e::UiBuilder::new()
                    .max_rect(info_rect)
                    .layout(e::Layout::left_to_right(e::Align::Center))
                    .id_salt("player_info"),
            );
            info_ui.shrink_clip_rect(info_rect);
            info_ui.spacing_mut().item_spacing = vec2(8., 0.);
            if layout.show_resolution {
                info_ui.label(R::new(&resolution).small().monospace().weak());
            }
            info_ui.with_layout(e::Layout::right_to_left(e::Align::Center), |ui| {
                let mut jump = false;
                player_timecode(ui, self.time, duration, fps, &mut self.status, &mut jump);
                if jump {
                    self.open_jump();
                }
            });
        }
        ui.add_space(PLAYER_ROW_GAP);
        let (controls_rect, _) =
            ui.allocate_exact_size(vec2(width, PLAYER_CONTROLS_HEIGHT), Sense::hover());
        let place = |rect: Rect| rect.translate(controls_rect.min.to_vec2());
        let left_rect = place(layout.left);
        let center_rect = place(layout.center);
        let right_rect = place(layout.right);
        {
            let mut left_ui = ui.new_child(
                e::UiBuilder::new()
                    .max_rect(left_rect)
                    .layout(e::Layout::left_to_right(e::Align::Center))
                    .id_salt("player_left"),
            );
            left_ui.shrink_clip_rect(left_rect);
            left_ui.spacing_mut().item_spacing = vec2(PLAYER_GAP, 0.);
            self.player_controls_left(&mut left_ui, layout.mode)?;
        }
        {
            let mut center_ui = ui.new_child(
                e::UiBuilder::new()
                    .max_rect(center_rect)
                    .layout(e::Layout::left_to_right(e::Align::Center))
                    .id_salt("player_center"),
            );
            center_ui.shrink_clip_rect(center_rect);
            center_ui.spacing_mut().item_spacing = vec2(PLAYER_GAP, 0.);
            self.player_controls_center(&mut center_ui, layout, fps, last)?;
        }
        {
            let mut right_ui = ui.new_child(
                e::UiBuilder::new()
                    .max_rect(right_rect)
                    .layout(e::Layout::left_to_right(e::Align::Center))
                    .id_salt("player_right"),
            );
            right_ui.shrink_clip_rect(right_rect);
            right_ui.spacing_mut().item_spacing = vec2(PLAYER_GAP, 0.);
            self.player_controls_right(&mut right_ui, layout, fps, last, fullscreen)?;
        }
        self.player_apply_gain();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_frame_matches_displayed_timecode() {
        for (ms, fps, index, code) in [
            (0., 25., 0, "00:00:00:00"),
            (999., 25., 24, "00:00:00:24"),
            (1000., 25., 25, "00:00:01:00"),
            (1000., 29.97, 29, "00:00:00:29"),
        ] {
            assert_eq!(frame_index(ms, fps), index);
            assert_eq!(timecode(ms, fps), code);
        }
    }

    fn layout(width: f32) -> PlayerToolbarLayout {
        player_toolbar_layout(width)
    }

    #[test]
    fn player_toolbar_uses_wide_when_wide_enough() {
        let wide = layout(PLAYER_WIDE_THRESHOLD);
        assert_eq!(wide.mode, PlayerToolbarMode::Wide);
        assert!(wide.show_resolution);
        assert_eq!(wide.left.width(), PLAYER_WIDE_LEFT_WIDTH);
        assert_eq!(wide.center.width(), PLAYER_CENTER_FIVE_WIDTH);
        assert_eq!(wide.right.width(), PLAYER_WIDE_RIGHT_WIDTH);
    }

    #[test]
    fn player_toolbar_uses_compact_at_medium_width() {
        let compact = layout((PLAYER_COMPACT_THRESHOLD + PLAYER_WIDE_THRESHOLD) * 0.5);
        assert_eq!(compact.mode, PlayerToolbarMode::Compact);
        assert_eq!(compact.left.width(), PLAYER_COMPACT_LEFT_WIDTH);
        assert_eq!(compact.center.width(), PLAYER_CENTER_FIVE_WIDTH);
        assert_eq!(compact.right.width(), PLAYER_COMPACT_RIGHT_WIDTH);
    }

    #[test]
    fn player_toolbar_uses_narrow_at_small_width() {
        let narrow = layout(300.0);
        assert_eq!(narrow.mode, PlayerToolbarMode::Narrow);
        assert!(narrow.show_narrow_steps);
        assert!(narrow.show_narrow_fullscreen);
        assert_eq!(narrow.left.width(), 0.0);
        assert_eq!(narrow.center.width(), PLAYER_CENTER_THREE_WIDTH);
        assert_eq!(narrow.right.width(), PLAYER_NARROW_FULLSCREEN_WIDTH);

        let tiny = layout(100.0);
        assert_eq!(tiny.mode, PlayerToolbarMode::Narrow);
        assert!(!tiny.show_narrow_steps);
        assert!(!tiny.show_narrow_fullscreen);
        assert_eq!(tiny.center.width(), PLAYER_PLAY_SIZE);
        assert_eq!(tiny.right.width(), PLAYER_NARROW_MORE_WIDTH);
    }

    #[test]
    fn player_toolbar_tiny_widths_stay_non_negative() {
        for width in [
            0.0,
            1.0,
            40.0,
            60.0,
            95.0,
            96.0,
            -10.0,
            f32::NAN,
            f32::INFINITY,
        ] {
            let clamped = if width.is_finite() {
                width.max(0.0)
            } else {
                0.0
            };
            let layout = player_toolbar_layout(width);
            for rect in [layout.left, layout.center, layout.right] {
                assert!(!rect.any_nan(), "rect {rect:?} for width {width}");
                assert!(rect.width() >= 0.0, "rect {rect:?} for width {width}");
                assert!(rect.height() >= 0.0, "rect {rect:?} for width {width}");
                assert!(rect.min.x >= 0.0, "rect {rect:?} for width {width}");
                assert!(
                    rect.max.x <= clamped + 0.001,
                    "rect {rect:?} for width {width}"
                );
            }
        }
    }

    #[test]
    fn player_toolbar_layout_is_deterministic() {
        for width in [
            0.0, 95.0, 96.0, 155.0, 156.0, 215.0, 216.0, 308.0, 584.0, 1200.0,
        ] {
            assert_eq!(player_toolbar_layout(width), player_toolbar_layout(width));
        }
    }

    #[test]
    fn player_toolbar_thresholds_switch_modes_stably() {
        assert_eq!(
            layout(PLAYER_WIDE_THRESHOLD - 0.5).mode,
            PlayerToolbarMode::Compact
        );
        assert_eq!(layout(PLAYER_WIDE_THRESHOLD).mode, PlayerToolbarMode::Wide);
        assert_eq!(
            layout(PLAYER_COMPACT_THRESHOLD - 0.5).mode,
            PlayerToolbarMode::Narrow
        );
        assert_eq!(
            layout(PLAYER_COMPACT_THRESHOLD).mode,
            PlayerToolbarMode::Compact
        );
        assert!(!layout(PLAYER_NARROW_STEPS_THRESHOLD - 0.5).show_narrow_steps);
        assert!(layout(PLAYER_NARROW_STEPS_THRESHOLD).show_narrow_steps);
        assert!(!layout(PLAYER_NARROW_FULLSCREEN_THRESHOLD - 0.5).show_narrow_fullscreen);
        assert!(layout(PLAYER_NARROW_FULLSCREEN_THRESHOLD).show_narrow_fullscreen);
    }

    #[test]
    fn player_center_is_centered_when_width_is_sufficient() {
        for width in [
            PLAYER_NARROW_MIN_WIDTH,
            120.0,
            PLAYER_NARROW_STEPS_THRESHOLD,
            180.0,
            PLAYER_NARROW_FULLSCREEN_THRESHOLD,
            260.0,
            PLAYER_COMPACT_THRESHOLD,
            450.0,
            PLAYER_WIDE_THRESHOLD,
            1000.0,
        ] {
            let layout = layout(width);
            assert!(
                (layout.center.center().x - width * 0.5).abs() <= 0.001,
                "width {width}: {:?}",
                layout.center
            );
        }
    }

    #[test]
    fn player_regions_do_not_overlap_at_supported_widths() {
        for width in [
            PLAYER_NARROW_MIN_WIDTH,
            120.0,
            PLAYER_NARROW_STEPS_THRESHOLD,
            PLAYER_NARROW_FULLSCREEN_THRESHOLD,
            300.0,
            PLAYER_COMPACT_THRESHOLD,
            450.0,
            PLAYER_WIDE_THRESHOLD,
            1000.0,
        ] {
            let layout = layout(width);
            assert!(
                layout.left.max.x <= layout.center.min.x + 0.001,
                "left/center overlap at {width}: {:?}",
                layout
            );
            assert!(
                layout.center.max.x <= layout.right.min.x + 0.001,
                "center/right overlap at {width}: {:?}",
                layout
            );
        }
    }

    #[test]
    fn transport_steps_by_frames_and_clamps_to_scene() {
        let mut studio = Studio {
            time: 500.5,
            setup: true,
            ..Default::default()
        };
        studio.seek_frame(1, 30., 900.);
        assert_eq!(timecode(studio.time, 30.), "00:00:00:16");
        assert!(!studio.setup);
        studio.seek_frame(-1, 30., 900.);
        assert_eq!(studio.time, 500.);
        studio.time = 900.;
        studio.seek_frame(1, 30., 900.);
        assert_eq!(studio.time, 900.);
        studio.time = 0.;
        studio.seek_frame(-1, 30., 900.);
        assert_eq!(studio.time, 0.);
    }
}

pub(super) fn last_frame_time(duration: f32, fps: f32) -> f32 {
    ((duration * fps / 1000.).ceil() - 1.).max(0.) * 1000. / fps
}
