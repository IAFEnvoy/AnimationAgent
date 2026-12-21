use super::*;

pub(super) fn text_edit(
    ui: &mut Ui,
    value: &mut String,
    multiline: bool,
    enabled: bool,
    rows: Option<usize>,
) {
    let widget = if multiline {
        let mut widget = TextEdit::multiline(value).desired_rows(rows.unwrap_or(3));
        widget = widget.desired_width(f32::INFINITY);
        widget
    } else if rows.is_some() {
        TextEdit::singleline(value).desired_width(180.)
    } else {
        TextEdit::singleline(value).desired_width(f32::INFINITY)
    };
    ui.add_enabled(enabled, widget);
}

pub(super) fn origin_badge(ui: &mut Ui, origin: FactOrigin) {
    let color = match origin {
        FactOrigin::User => theme::ACCENT,
        FactOrigin::Source => C::from_rgb(126, 205, 160),
        FactOrigin::Inferred => C::from_rgb(220, 184, 108),
        FactOrigin::Invented => C::from_rgb(206, 148, 206),
    };
    ui.label(
        R::new(format!("{} · {}", origin.label(), origin_short(origin)))
            .size(10.)
            .color(color),
    );
}

fn origin_short(origin: FactOrigin) -> &'static str {
    match origin {
        FactOrigin::User => "user",
        FactOrigin::Source => "source",
        FactOrigin::Inferred => "inferred",
        FactOrigin::Invented => "invented",
    }
}

pub(super) fn section(ui: &mut Ui, title: &str) {
    ui.add_space(8.);
    ui.label(R::new(title).strong().size(14.));
    ui.separator();
}

pub(super) fn prop(ui: &mut Ui, label: &str, value: &str) {
    ui.label(R::new(label).size(11.).color(theme::MUTED));
    ui.add(e::Label::new(R::new(value).monospace()).truncate())
        .on_hover_text(value);
    ui.add_space(3.);
}

pub(super) fn row_button(ui: &mut Ui, label: &str, selected: bool) -> bool {
    let width = ui.available_width();
    ui.add(
        e::Button::new(R::new(label).size(13.))
            .selected(selected)
            .truncate()
            .min_size(vec2(width, 21.)),
    )
    .on_hover_text(label)
    .clicked()
}

pub(super) fn heading(ui: &mut Ui, title: &str) {
    ui.add_space(2.);
    ui.label(R::new(title).strong().size(17.));
}

pub(super) fn field_label(ui: &mut Ui, label: &str) {
    ui.add_space(5.);
    ui.label(R::new(label).size(12.).color(theme::MUTED));
}

pub(super) fn edit_single(
    ui: &mut Ui,
    value: &mut String,
    editable: bool,
    edited: &mut bool,
    width: Option<f32>,
) {
    let response = ui.add_enabled(
        editable,
        TextEdit::singleline(value).desired_width(width.unwrap_or(f32::INFINITY)),
    );
    if response.changed() {
        *edited = true;
    }
}

pub(super) fn edit_multi(
    ui: &mut Ui,
    value: &mut String,
    rows: usize,
    editable: bool,
    edited: &mut bool,
) {
    let response = ui.add_enabled(
        editable,
        TextEdit::multiline(value)
            .desired_rows(rows)
            .desired_width(f32::INFINITY),
    );
    if response.changed() {
        *edited = true;
    }
}

pub(super) fn central_header(ui: &mut Ui, doc: &mut Aascript, editable: bool, edited: &mut bool) {
    let kind = doc.header().input.kind;
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 150.).max(220.);
        let response = ui.add_enabled(
            editable,
            TextEdit::singleline(&mut doc.header_mut().title)
                .hint_text("剧本标题")
                .font(e::FontId::proportional(18.0))
                .desired_width(width),
        );
        if response.changed() {
            *edited = true;
        }
        ui.label(R::new(kind.label()).size(12.).color(theme::MUTED))
            .on_hover_text(kind.contract());
        if !editable {
            ui.colored_label(theme::DANGER, "只读");
        }
    });
    ui.add_space(2.);
    ui.separator();
}
