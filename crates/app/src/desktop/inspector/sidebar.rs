use super::{script, *};
use crate::desktop::appearance;
use egui::{Align, Button, Label, Layout, RichText, ScrollArea};

pub(in crate::desktop) struct ScriptSelection {
    pub index: usize,
    pub start: f32,
}

pub(in crate::desktop) fn script_list(
    ui: &mut Ui,
    doc: &mut Document,
    search: &mut String,
) -> (Option<ScriptSelection>, bool) {
    let (added, batch) = ui
        .horizontal(|ui| {
            let added = script::add_menu(ui, doc);
            let batch = ui
                .with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let needs_audio = arr(doc.scene(), "script").iter().any(|block| {
                        block["type"] != "action"
                            && !st(block, "text").trim().is_empty()
                            && !block["ttsConfig"]["audioPath"].is_string()
                    });
                    ui.add_enabled(needs_audio, Button::new("批量配音"))
                        .on_hover_text("为本场还没有配音的台词合成语音")
                        .clicked()
                })
                .inner;
            (added, batch)
        })
        .inner;
    if added {
        search.clear();
    }
    let mut pick = None;
    egui::CollapsingHeader::new("整集剧本").show(ui, |ui| {
        ScrollArea::vertical()
            .id_salt("episode-script")
            .max_height(200.)
            .show(ui, |ui| {
                for (sc, s) in arr(&doc.p["episodes"][doc.ep], "scenes").iter().enumerate() {
                    let script = arr(s, "script");
                    egui::CollapsingHeader::new(format!(
                        "{} · {}  ({} 段)",
                        sc + 1,
                        st(s, "title"),
                        script.len()
                    ))
                    .id_salt(st(s, "id"))
                    .default_open(sc == doc.sc)
                    .show(ui, |ui| {
                        let mut at = 0.;
                        for (i, b) in script.iter().enumerate() {
                            let label = format!(
                                "{} · {}  {}",
                                stamp(at),
                                script::kind_label(b),
                                st(b, "text")
                            );
                            if ui
                                .add(
                                    Button::new(label)
                                        .selected(sc == doc.sc && i == doc.block)
                                        .truncate(),
                                )
                                .clicked()
                            {
                                pick = Some((sc, i, at));
                            }
                            at += duration(b);
                        }
                    });
                }
            });
    });
    if let Some((sc, index, start)) = pick {
        doc.select(doc.ep, sc);
        return (Some(ScriptSelection { index, start }), false);
    }
    let blocks = arr(doc.scene(), "script");
    if blocks.is_empty() {
        ui.weak("本场暂无片段。可新建旁白、对白或演出。");
        return (None, batch);
    }
    ui.add(
        TextEdit::singleline(search)
            .hint_text("搜索台词、类型或说话人")
            .desired_width(f32::INFINITY),
    );
    let query = search.trim().to_lowercase();
    let mut start = 0.;
    let mut selection = None;
    const ROW: f32 = 26.;
    let gap = ui.spacing().item_spacing.y;
    let rows = ((ui.available_height() * 0.34 + gap) / (ROW + gap))
        .floor()
        .clamp(2., 5.);
    let max_height = rows * (ROW + gap) - gap;
    ScrollArea::vertical()
        .id_salt("scene-script-list")
        .max_height(max_height)
        .show(ui, |ui| {
            let mut found = false;
            for (index, block) in blocks.iter().enumerate() {
                let position = start;
                start += duration(block);
                let category = script::kind_label(block);
                let actor = crate::project::cast::speaker_actor(doc.scene(), block);
                let speaker = arr(&doc.p, "actors")
                    .iter()
                    .find(|a| a["id"] == actor)
                    .map(|a| st(a, "name"))
                    .or_else(|| {
                        doc.objs()
                            .iter()
                            .find(|object| {
                                object["id"] == block["instanceId"]
                                    && block["instanceId"].is_string()
                            })
                            .map(|object| st(object, "name"))
                    })
                    .unwrap_or_default();
                let text = st(block, "text");
                if !query.is_empty()
                    && ![category, speaker, text]
                        .iter()
                        .any(|field| field.to_lowercase().contains(&query))
                {
                    continue;
                }
                found = true;
                let title = if text.trim().is_empty() {
                    if category == "演出" {
                        "演出片段"
                    } else {
                        "空台词"
                    }
                } else {
                    text
                };
                let heading = if speaker.is_empty() {
                    category.to_owned()
                } else {
                    speaker.to_owned()
                };
                let label = format!(
                    "{}  {}",
                    heading,
                    title.split_whitespace().collect::<Vec<_>>().join(" ")
                );
                let response = ui.add_sized(
                    [ui.available_width(), ROW],
                    Button::new("")
                        .left_text(RichText::new(format!("{}  {label}", stamp(position))).size(12.))
                        .selected(index == doc.block)
                        .truncate(),
                );
                if response.clicked() {
                    selection = Some(ScriptSelection {
                        index,
                        start: position,
                    });
                }
                response.on_hover_text(if speaker.is_empty() {
                    title.to_owned()
                } else {
                    format!("{speaker} · {title}")
                });
            }
            if !found {
                ui.add(Label::new(
                    RichText::new("没有匹配的片段").color(appearance::MUTED),
                ));
            }
        });
    if added {
        selection = Some(ScriptSelection {
            index: doc.block,
            start: blocks.iter().take(doc.block).map(duration).sum(),
        });
    }
    (selection, batch)
}

pub(in crate::desktop) use script::script_detail;

fn stamp(ms: f32) -> String {
    let tenths = (ms / 100.).floor() as u64;
    format!(
        "{:02}:{:02}.{}",
        tenths / 600,
        tenths / 10 % 60,
        tenths % 10
    )
}
