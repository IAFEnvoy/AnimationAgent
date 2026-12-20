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
        style.spacing.window_margin = e::Margin::symmetric(18, 16);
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

pub(super) fn icon() -> e::IconData {
    let image = image::load_from_memory(include_bytes!("../../assets/logo.png"))
        .expect("embedded application logo")
        .into_rgba8();
    e::IconData {
        width: image.width(),
        height: image.height(),
        rgba: image.into_raw(),
    }
}

pub(super) fn logo(ui: &mut Ui, size: f32) {
    let id = e::Id::unique("animation-agent-logo");
    let texture = ui
        .ctx()
        .data(|d| d.get_temp::<e::TextureHandle>(id))
        .unwrap_or_else(|| {
            let icon = icon();
            let image = e::ColorImage::from_rgba_unmultiplied(
                [icon.width as usize, icon.height as usize],
                &icon.rgba,
            );
            let handle = ui
                .ctx()
                .load_texture("logo", image, e::TextureOptions::LINEAR);
            ui.ctx().data_mut(|d| d.insert_temp(id, handle.clone()));
            handle
        });
    ui.image((texture.id(), vec2(size, size)));
}

pub(super) fn welcome_art(ui: &mut Ui) {
    ui.allocate_ui_with_layout(
        vec2(276., 240.),
        e::Layout::centered_and_justified(e::Direction::TopDown),
        |ui| logo(ui, 208.),
    );
}
