use eframe::egui as e;
use e::{Color32 as C, Stroke, vec2};

pub const CHROME: C = C::from_rgb(41, 44, 50);
pub const SURFACE: C = C::from_rgb(37, 40, 46);
pub const LINE: C = C::from_rgb(23, 25, 29);
pub const MUTED: C = C::from_rgb(172, 181, 194);
pub const ACCENT: C = C::from_rgb(132, 194, 255);
pub const PANEL: C = C::from_rgb(25, 27, 32);
pub const DANGER: C = C::from_rgb(238, 124, 124);

pub fn install_fonts(ctx: &e::Context) {
    let mut fonts = e::FontDefinitions::default();
    if let Ok(data) = std::fs::read("C:/Windows/Fonts/msyh.ttc") {
        fonts
            .font_data
            .insert("YaHei".into(), e::FontData::from_owned(data).into());
        for names in fonts.families.values_mut() {
            names.push("YaHei".into());
        }
        ctx.set_fonts(fonts);
    }
}

pub fn install(ctx: &e::Context) {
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
    theme.card_radius = 10.;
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
        style.spacing.window_margin = e::Margin::symmetric(18, 16);
        style.spacing.item_spacing = vec2(7., 6.);
    });
}

pub fn frame(fill: C, x: i8, y: i8) -> e::Frame {
    e::Frame::new()
        .fill(fill)
        .inner_margin(e::Margin::symmetric(x, y))
}

pub fn central_frame() -> e::Frame {
    e::Frame::new()
        .fill(PANEL)
        .inner_margin(e::Margin::symmetric(18, 12))
}

pub fn side_frame() -> e::Frame {
    e::Frame::new()
        .fill(SURFACE)
        .inner_margin(e::Margin::symmetric(10, 10))
}

pub fn status_frame() -> e::Frame {
    e::Frame::new()
        .fill(CHROME)
        .inner_margin(e::Margin::symmetric(12, 2))
}
