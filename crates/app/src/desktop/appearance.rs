use super::*;

pub(super) const CHROME: C = C::from_rgb(41, 44, 50);
pub(super) const SURFACE: C = C::from_rgb(37, 40, 46);
pub(super) const LINE: C = C::from_rgb(23, 25, 29);
pub(super) const MUTED: C = C::from_rgb(172, 181, 194);
pub(super) const ACCENT: C = C::from_rgb(132, 194, 255);

pub(super) fn install(ctx: &e::Context) {
    let mut theme = elegance::Theme::slate();
    let p = &mut theme.palette;
    p.bg = C::from_rgb(25, 27, 32);
    p.card = SURFACE;
    p.input_bg = C::from_rgb(27, 30, 35);
    p.border = LINE;
    p.text = C::from_rgb(216, 219, 225);
    p.text_muted = MUTED;
    p.text_faint = C::from_rgb(167, 175, 187);
    p.focus = ACCENT;
    p.blue = C::from_rgb(46, 111, 184);
    p.blue_hover = C::from_rgb(53, 115, 188);
    theme.typography.heading = 17.;
    theme.typography.body = 14.;
    theme.typography.button = 13.;
    theme.typography.small = 12.;
    theme.control_radius = 6.;
    theme.control_padding_x = 10.;
    theme.control_padding_y = 4.;
    theme.card_radius = 14.;
    theme.install(ctx);
    ctx.global_style_mut(|style| {
        let visuals = &mut style.visuals;
        visuals.weak_text_color = Some(MUTED);
        visuals.window_fill = C::from_rgb(40, 44, 52);
        visuals.window_stroke = Stroke::new(1., C::from_rgb(80, 86, 98));
        visuals.widgets.inactive.weak_bg_fill = C::from_rgb(57, 62, 71);
        visuals.widgets.hovered.weak_bg_fill = C::from_rgb(73, 85, 103);
        visuals.widgets.hovered.bg_fill = C::from_rgb(73, 85, 103);
        visuals.widgets.open.weak_bg_fill = C::from_rgb(57, 62, 71);
        visuals.widgets.open.bg_fill = C::from_rgb(57, 62, 71);
        visuals.selection.bg_fill = C::from_rgb(47, 78, 107);
        style.spacing.item_spacing = vec2(7., 6.);
    });
}

pub(super) fn frame(fill: C, x: i8, y: i8) -> e::Frame {
    e::Frame::new()
        .fill(fill)
        .inner_margin(e::Margin::symmetric(x, y))
}

pub(super) fn eyebrow(ui: &mut Ui, text: &str) {
    ui.label(R::new(text).size(11.).strong().color(MUTED));
}

pub(super) fn play_mark(ui: &mut Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 7., ACCENT);
    play_triangle(p, rect.center(), size * 0.19, C::from_rgb(39, 31, 81));
}

fn play_triangle(p: &e::Painter, center: Pos2, scale: f32, color: C) {
    p.add(e::Shape::convex_polygon(
        vec![
            center + scale * vec2(-0.65, -1.),
            center + scale * vec2(1.05, 0.),
            center + scale * vec2(-0.65, 1.),
        ],
        color,
        Stroke::NONE,
    ));
}

pub(super) fn welcome_art(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(276., 240.), Sense::hover());
    let paint = ui.painter_at(rect);
    paint.rect_filled(rect, 10., C::from_rgb(29, 27, 51));
    for y in (14..240).step_by(16) {
        for x in (14..276).step_by(16) {
            paint.circle_filled(rect.min + vec2(x as f32, y as f32), 1., LINE);
        }
    }
    let center = rect.center() - vec2(0., 20.);
    let screen = Rect::from_center_size(center, vec2(194., 110.));
    paint.rect_filled(screen.translate(vec2(7., 8.)), 11., C::from_rgb(21, 20, 39));
    paint.rect(
        screen,
        11.,
        C::from_rgb(53, 44, 98),
        Stroke::new(1., ACCENT.gamma_multiply(0.55)),
        e::StrokeKind::Inside,
    );
    paint.circle_stroke(center, 32., Stroke::new(1., ACCENT.gamma_multiply(0.55)));
    paint.circle_filled(center, 23., ACCENT);
    play_triangle(&paint, center, 9., C::from_rgb(39, 31, 81));
    let track = Rect::from_center_size(center + vec2(0., 86.), vec2(194., 24.));
    paint.rect_filled(track, 6., INK);
    for (offset, width, color) in [
        (6., 55., LILAC),
        (65., 43., MINT),
        (112., 76., C::from_rgb(76, 68, 126)),
    ] {
        paint.rect_filled(
            Rect::from_min_size(track.min + vec2(offset, 7.), vec2(width, 10.)),
            3.,
            color,
        );
    }
    let head = track.min + vec2(86., -4.);
    paint.line_segment([head, head + vec2(0., 32.)], Stroke::new(1., C::WHITE));
    paint.circle_filled(head, 3., C::WHITE);
}
