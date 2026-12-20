use super::{
    appearance,
    startup::{Action, Phase, State},
    *,
};

const ACTIVITY_DELAY: Duration = Duration::from_millis(180);
const LONG_WAIT: Duration = Duration::from_secs(10);
const ACTIVITY_REPAINT: Duration = Duration::from_millis(33);
const CONTENT_MAX_WIDTH: f32 = 448.;
const CONTENT_SIDE_INSET: f32 = 24.;
const BRAND_TOP_OFFSET: f32 = 104.;
const BRAND_LOGO_SIZE: f32 = 52.;
const ACTIVITY_BAR_MAX_WIDTH: f32 = 320.;
const ACTIVITY_BAR_HEIGHT: f32 = 4.;
const ERROR_DETAILS_MAX_HEIGHT: f32 = 196.;
const RETRY_WIDTH: f32 = 96.;
const WELCOME_WIDTH: f32 = 112.;
const COPY_WIDTH: f32 = 124.;
const BUTTON_ROW_HEIGHT: f32 = 26.;

#[derive(Clone, Copy, Debug, PartialEq)]
enum ViewState {
    Brand,
    Closing,
    Failure,
    Loading { phase: Phase, long_wait: bool },
}

pub(super) fn show(ui: &mut Ui, state: State<'_>) -> Action {
    let mut action = Action::None;
    e::CentralPanel::default()
        .frame(e::Frame::new().fill(appearance::CHROME))
        .show(ui, |ui| {
            action = show_content(ui, &state);
        });
    action
}

fn view_state(state: &State<'_>) -> ViewState {
    if state.closing {
        ViewState::Closing
    } else if state.error.is_some() || state.phase == Phase::Failed {
        ViewState::Failure
    } else if state.elapsed < ACTIVITY_DELAY {
        ViewState::Brand
    } else {
        ViewState::Loading {
            phase: state.phase,
            long_wait: state.elapsed >= LONG_WAIT,
        }
    }
}

fn loading_text(phase: Phase) -> &'static str {
    match phase {
        Phase::Configuration => "正在读取配置…",
        Phase::InspectPack => "正在检查工程包…",
        Phase::Unpack => "正在解包工程…",
        Phase::Open => "正在打开工程并核对素材…",
        Phase::Failed => "启动未完成",
    }
}

fn long_wait_text(elapsed: Duration) -> Option<String> {
    (elapsed >= LONG_WAIT).then(|| format!("仍在处理 · 已用时 {} 秒", elapsed.as_secs()))
}

fn error_detail(error: Option<&str>) -> &str {
    error
        .filter(|text| !text.trim().is_empty())
        .unwrap_or("启动未完成，请重试。")
}

fn resolve_action(retry: bool, welcome: bool, copy: bool) -> Action {
    if retry {
        Action::Retry
    } else if welcome {
        Action::Welcome
    } else if copy {
        Action::Copy
    } else {
        Action::None
    }
}

fn content_width(available: f32) -> f32 {
    (available - CONTENT_SIDE_INSET * 2.)
        .max(0.)
        .min(CONTENT_MAX_WIDTH)
}

fn content_top(bounds: Rect) -> f32 {
    let lower = bounds.top() + 16.;
    let upper = (bounds.bottom() - 152.).max(lower);
    (bounds.center().y - BRAND_TOP_OFFSET).clamp(lower, upper)
}

fn show_content(ui: &mut Ui, state: &State<'_>) -> Action {
    let bounds = ui.available_rect_before_wrap();
    let width = content_width(bounds.width());
    let top = content_top(bounds);
    let bottom = (bounds.bottom() - 16.).max(top + 1.);
    if width < 1. || bottom <= top {
        return Action::None;
    }
    let column = Rect::from_min_max(
        pos2(bounds.center().x - width * 0.5, top),
        pos2(bounds.center().x + width * 0.5, bottom),
    );
    let mut action = Action::None;
    ui.scope_builder(
        e::UiBuilder::new()
            .max_rect(column)
            .layout(e::Layout::top_down(e::Align::Center)),
        |ui| {
            ui.set_width(width);
            brand(ui);
            match view_state(state) {
                ViewState::Brand => {}
                ViewState::Closing => activity(ui, width, "正在等待后台任务结束…", None),
                ViewState::Loading { phase, long_wait } => activity(
                    ui,
                    width,
                    loading_text(phase),
                    long_wait.then_some(state.elapsed),
                ),
                ViewState::Failure => action = failure(ui, width, state.error),
            }
        },
    );
    action
}

fn brand(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(BRAND_LOGO_SIZE, BRAND_LOGO_SIZE), Sense::hover());
    let painter = ui.painter();
    painter.rect(
        rect,
        13.,
        appearance::SURFACE,
        Stroke::new(1., appearance::LINE),
        e::StrokeKind::Inside,
    );
    let text = ui.visuals().text_color();
    let stroke = Stroke::new(2.4, text);
    let apex = pos2(rect.center().x, rect.top() + 13.);
    painter.line_segment([pos2(rect.left() + 15., rect.bottom() - 14.), apex], stroke);
    painter.line_segment(
        [apex, pos2(rect.right() - 15., rect.bottom() - 14.)],
        stroke,
    );
    painter.line_segment(
        [
            pos2(rect.left() + 21., rect.bottom() - 23.),
            pos2(rect.right() - 21., rect.bottom() - 23.),
        ],
        Stroke::new(2.4, appearance::ACCENT),
    );
    ui.add_space(15.);
    ui.add(e::Label::new(R::new("AnimationAgent").size(28.).strong()).selectable(false));
    ui.add_space(3.);
    ui.add(
        e::Label::new(R::new("动画工作台").size(14.).color(appearance::MUTED)).selectable(false),
    );
}

fn activity(ui: &mut Ui, width: f32, text: &str, elapsed: Option<Duration>) {
    ui.add_space(28.);
    activity_bar(ui, width.min(ACTIVITY_BAR_MAX_WIDTH));
    ui.add_space(12.);
    ui.add(
        e::Label::new(R::new(text).size(13.))
            .wrap()
            .selectable(false),
    );
    if let Some(elapsed) = elapsed
        && let Some(text) = long_wait_text(elapsed)
    {
        ui.add_space(4.);
        ui.add(
            e::Label::new(R::new(text).size(12.).color(appearance::MUTED))
                .wrap()
                .selectable(false),
        );
    }
    // The startup worker paints no progress GUI itself; animate only while it owns the view.
    ui.ctx().request_repaint_after(ACTIVITY_REPAINT);
}

fn activity_bar(ui: &mut Ui, width: f32) {
    if width <= 0. {
        return;
    }
    let (rect, _) = ui.allocate_exact_size(vec2(width, ACTIVITY_BAR_HEIGHT), Sense::hover());
    let radius = ACTIVITY_BAR_HEIGHT * 0.5;
    ui.painter().rect_filled(rect, radius, appearance::LINE);
    let segment = (rect.width() * 0.28).max(12.).min(rect.width());
    let travel = (rect.width() - segment).max(0.);
    let time = ui.input(|input| input.time) as f32;
    let cycle = (time / 2.2).fract();
    let position = 1. - (cycle * 2. - 1.).abs();
    let active = Rect::from_min_size(
        rect.min + vec2(travel * position, 0.),
        vec2(segment, rect.height()),
    );
    ui.painter().rect_filled(active, radius, appearance::ACCENT);
}

fn failure(ui: &mut Ui, width: f32, error: Option<&str>) -> Action {
    ui.add_space(24.);
    ui.add(e::Label::new(R::new("启动未完成").size(21.).strong()).selectable(false));
    ui.add_space(4.);
    ui.add(
        e::Label::new(
            R::new("重试当前步骤，或先返回欢迎页。")
                .size(13.)
                .color(appearance::MUTED),
        )
        .wrap()
        .selectable(false),
    );
    ui.add_space(14.);
    let inner_height = (ui.available_height() - 66.).clamp(0., ERROR_DETAILS_MAX_HEIGHT);
    let inner_width = (width - 28.).max(0.);
    let text = error_detail(error);
    let color = ui.visuals().text_color();
    let job = error_layout(text, inner_width, color);
    e::Frame::new()
        .fill(appearance::SURFACE)
        .stroke(Stroke::new(1., appearance::LINE))
        .corner_radius(8.)
        .inner_margin(e::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(inner_width);
            e::ScrollArea::vertical()
                .id_salt("startup-error-details")
                .max_height(inner_height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.add(e::Label::new(job).wrap().selectable(true));
                });
        });
    ui.add_space(14.);
    error_actions(ui, width)
}

fn error_layout(text: &str, width: f32, color: C) -> e::text::LayoutJob {
    let mut job =
        e::text::LayoutJob::simple(text.to_owned(), e::FontId::proportional(13.), color, width);
    job.wrap.break_anywhere = true;
    job
}

fn error_actions(ui: &mut Ui, width: f32) -> Action {
    let spacing = ui.spacing().item_spacing.x;
    let row_width = RETRY_WIDTH + WELCOME_WIDTH + COPY_WIDTH + spacing * 2.;
    let mut action = Action::None;
    if width >= row_width {
        ui.allocate_ui_with_layout(
            vec2(row_width, BUTTON_ROW_HEIGHT),
            e::Layout::left_to_right(e::Align::Center),
            |ui| {
                let retry = ui
                    .add(elegance::Button::new("重试").min_width(RETRY_WIDTH))
                    .clicked();
                let welcome = ui
                    .add(
                        elegance::Button::new("返回欢迎页")
                            .outline()
                            .min_width(WELCOME_WIDTH),
                    )
                    .clicked();
                let copy = ui
                    .add(
                        elegance::Button::new("复制错误详情")
                            .outline()
                            .min_width(COPY_WIDTH),
                    )
                    .clicked();
                action = resolve_action(retry, welcome, copy);
            },
        );
    } else {
        let button_width = width.min(180.);
        let retry = ui
            .add(elegance::Button::new("重试").min_width(button_width))
            .clicked();
        ui.add_space(6.);
        let welcome = ui
            .add(
                elegance::Button::new("返回欢迎页")
                    .outline()
                    .min_width(button_width),
            )
            .clicked();
        ui.add_space(6.);
        let copy = ui
            .add(
                elegance::Button::new("复制错误详情")
                    .outline()
                    .min_width(button_width),
            )
            .clicked();
        action = resolve_action(retry, welcome, copy);
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_handles_sub_minimum_width() {
        e::Context::default()
            .run_ui(Default::default(), |ui| activity_bar(ui, 5.))
            .drop_without_applying_deltas();
    }

    fn make_state<'a>(
        phase: Phase,
        elapsed: Duration,
        error: Option<&'a str>,
        closing: bool,
    ) -> State<'a> {
        State {
            closing,
            phase,
            elapsed,
            error,
        }
    }

    fn paint(state: State<'_>, size: e::Vec2) -> (Action, Vec<e::epaint::ClippedShape>) {
        let ctx = e::Context::default();
        appearance::install(&ctx);
        let input = e::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            ..Default::default()
        };
        let State {
            closing,
            phase,
            elapsed,
            error,
        } = state;
        let mut action = Action::None;
        let mut output = ctx.run_ui(input, |ui| {
            action = show(
                ui,
                State {
                    closing,
                    phase,
                    elapsed,
                    error,
                },
            );
        });
        let shapes = std::mem::take(&mut output.shapes);
        output.drop_without_applying_deltas();
        (action, shapes)
    }

    fn assert_inside(shapes: &[e::epaint::ClippedShape], size: e::Vec2) {
        let bounds = Rect::from_min_size(Pos2::ZERO, size);
        for shape in shapes {
            let rect = shape.shape.visual_bounding_rect();
            if !rect.is_finite() || rect.min.x > rect.max.x || rect.min.y > rect.max.y {
                continue;
            }
            assert!(
                bounds.expand(1.).contains_rect(rect),
                "{rect:?} escaped {bounds:?}"
            );
        }
    }

    fn assert_horizontally_inside(shapes: &[e::epaint::ClippedShape], size: e::Vec2) {
        let bounds = Rect::from_min_size(Pos2::ZERO, size);
        for shape in shapes {
            let rect = shape.shape.visual_bounding_rect();
            if !rect.is_finite() || rect.min.x > rect.max.x || rect.min.y > rect.max.y {
                continue;
            }
            assert!(
                rect.min.x >= bounds.left() - 1. && rect.max.x <= bounds.right() + 1.,
                "{rect:?} escaped {bounds:?} horizontally"
            );
        }
    }

    #[test]
    fn short_task_shows_only_the_stable_brand_view() {
        let state = make_state(
            Phase::Configuration,
            Duration::from_millis(179),
            None,
            false,
        );
        assert_eq!(view_state(&state), ViewState::Brand);
    }

    #[test]
    fn activity_starts_at_180ms() {
        let state = make_state(
            Phase::Configuration,
            Duration::from_millis(180),
            None,
            false,
        );
        assert_eq!(
            view_state(&state),
            ViewState::Loading {
                phase: Phase::Configuration,
                long_wait: false,
            }
        );
    }

    #[test]
    fn configuration_phase_has_its_real_status_text() {
        assert_eq!(loading_text(Phase::Configuration), "正在读取配置…");
    }

    #[test]
    fn project_phase_has_its_real_status_text() {
        assert_eq!(loading_text(Phase::InspectPack), "正在检查工程包…");
        assert_eq!(loading_text(Phase::Open), "正在打开工程并核对素材…");
    }

    #[test]
    fn unpack_phase_has_its_real_status_text() {
        assert_eq!(loading_text(Phase::Unpack), "正在解包工程…");
    }

    #[test]
    fn long_wait_starts_at_ten_seconds() {
        assert_eq!(long_wait_text(Duration::from_millis(9999)), None);
        assert_eq!(
            long_wait_text(Duration::from_secs(10)).as_deref(),
            Some("仍在处理 · 已用时 10 秒")
        );
        assert_eq!(
            long_wait_text(Duration::from_millis(12_400)).as_deref(),
            Some("仍在处理 · 已用时 12 秒")
        );
        let state = make_state(Phase::Open, Duration::from_secs(10), None, false);
        assert_eq!(
            view_state(&state),
            ViewState::Loading {
                phase: Phase::Open,
                long_wait: true,
            }
        );
    }

    #[test]
    fn error_takes_priority_over_loading_immediately() {
        let state = make_state(Phase::Open, Duration::ZERO, Some("无法打开工程"), false);
        assert_eq!(view_state(&state), ViewState::Failure);
        let failed = make_state(Phase::Failed, Duration::from_secs(30), None, false);
        assert_eq!(view_state(&failed), ViewState::Failure);
    }

    #[test]
    fn closing_takes_priority_over_loading_and_errors() {
        let loading = make_state(Phase::Open, Duration::from_secs(30), None, true);
        assert_eq!(view_state(&loading), ViewState::Closing);
        let failed = make_state(Phase::Open, Duration::ZERO, Some("无法打开工程"), true);
        assert_eq!(view_state(&failed), ViewState::Closing);
    }

    #[test]
    fn error_buttons_map_to_only_the_requested_action() {
        assert_eq!(resolve_action(false, false, false), Action::None);
        assert_eq!(resolve_action(true, false, false), Action::Retry);
        assert_eq!(resolve_action(false, true, false), Action::Welcome);
        assert_eq!(resolve_action(false, false, true), Action::Copy);
        assert_eq!(resolve_action(true, true, true), Action::Retry);
    }

    #[test]
    fn long_chinese_error_and_path_do_not_expand_horizontally() {
        let error = format!(
            "无法打开工程：C:\\{}工程.aaproj\n中文错误说明：{}\nZIP 解析失败：{}",
            "这是一个很长的中文目录名称\\".repeat(60),
            "详细错误信息，包含中文、English 和很长的文件名。".repeat(120),
            "compressed-entry-name-".repeat(80)
        );
        let size = vec2(1000., 620.);
        let state = make_state(Phase::Open, Duration::from_millis(50), Some(&error), false);
        let (action, shapes) = paint(state, size);
        assert_eq!(action, Action::None);
        assert!(!shapes.is_empty());
        assert_horizontally_inside(&shapes, size);
    }

    #[test]
    fn valid_window_sizes_paint_loading_and_recovery_views() {
        for size in [vec2(1280., 800.), vec2(1120., 720.), vec2(1000., 620.)] {
            let loading = make_state(Phase::Unpack, Duration::from_millis(500), None, false);
            let (action, shapes) = paint(loading, size);
            assert_eq!(action, Action::None);
            assert!(!shapes.is_empty());
            assert_inside(&shapes, size);

            let failed = make_state(Phase::Open, Duration::ZERO, Some("无法读取工程文件"), false);
            let (action, shapes) = paint(failed, size);
            assert_eq!(action, Action::None);
            assert!(!shapes.is_empty());
            assert_inside(&shapes, size);

            let closing = make_state(Phase::Open, Duration::from_millis(50), None, true);
            let (action, shapes) = paint(closing, size);
            assert_eq!(action, Action::None);
            assert!(!shapes.is_empty());
            assert_inside(&shapes, size);
        }
    }
}
