//! Read-only Markdown for chat panes. Neither app enables file or HTTP image loaders.
use egui::{Id, OutputCommand, Rect, ScrollArea, Ui, vec2};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy)]
struct Measurement {
    content: Id,
    height: f32,
}

fn permitted(cmd: &OutputCommand) -> bool {
    match cmd {
        OutputCommand::OpenUrl(link) => {
            (link.url.starts_with("https://") || link.url.starts_with("http://"))
                && !link.url.chars().any(char::is_control)
        }
        _ => true,
    }
}

/// `salt` identifies the message, not its text: streaming must keep stable widget IDs.
pub fn show(ui: &mut Ui, salt: impl std::hash::Hash + std::fmt::Debug, text: &str) {
    let id = ui.make_persistent_id(("aa-markdown", salt));
    let width = ui.available_width().max(1.);
    let content = Id::unique((
        text,
        width.to_bits(),
        ui.ctx().pixels_per_point().to_bits(),
        ui.text_style_height(&egui::TextStyle::Body).to_bits(),
    ));
    if let Some(prev) = ui.data(|data| data.get_temp::<Measurement>(id))
        && prev.content == content
    {
        let size = vec2(width, prev.height);
        if !ui.is_rect_visible(Rect::from_min_size(ui.next_widget_position(), size)) {
            ui.allocate_space(size);
            return;
        }
    }
    let cache = ui.data_mut(|data| {
        data.get_temp_mut_or_default::<Arc<Mutex<CommonMarkCache>>>(Id::unique(
            "aa-commonmark-cache",
        ))
        .clone()
    });
    let before = ui.ctx().output(|out| out.commands.len());
    let response = ui.push_id(id, |ui| {
        // The outer chat owns vertical scrolling. Keep wide code and tables inside this reply.
        ScrollArea::horizontal()
            .auto_shrink([false, true])
            .max_width(width)
            .show(ui, |ui| {
                ui.set_width(width);
                ui.style_mut().interaction.selectable_labels = true;
                let mut cache = cache.lock().unwrap_or_else(|err| err.into_inner());
                CommonMarkViewer::new()
                    .indentation_spaces(2)
                    .table_column_spacing(10.)
                    .explicit_image_uri_scheme(true)
                    .show(ui, &mut cache, text);
            });
    });
    filter_links(ui, before);
    ui.data_mut(|data| {
        data.insert_temp(
            id,
            Measurement {
                content,
                height: response.response.rect.height(),
            },
        )
    });
}

fn filter_links(ui: &Ui, before: usize) {
    // Never dispatch local file paths or custom protocols from generated text.
    ui.ctx().output_mut(|out| {
        if out.commands.len() > before {
            let added = out.commands.split_off(before);
            out.commands.extend(added.into_iter().filter(permitted));
        }
    });
}

/// A standalone document owns its scroll position and viewport cache.
pub struct Reader {
    title: String,
    source: String,
    cache: CommonMarkCache,
    id: Id,
}
impl Reader {
    pub fn open(path: &std::path::Path) -> std::io::Result<Self> {
        use std::io::Read;
        const MAX: u64 = 2 * 1024 * 1024;
        let mut source = String::new();
        std::fs::File::open(path)?
            .take(MAX + 1)
            .read_to_string(&mut source)?;
        if source.len() as u64 > MAX {
            return Err(std::io::Error::other("Markdown 文件超过 2 MiB"));
        }
        Ok(Self {
            title: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            id: Id::unique(("md-document", path, &source)),
            source,
            cache: CommonMarkCache::default(),
        })
    }
    fn body(&mut self, ui: &mut Ui) {
        CommonMarkViewer::new()
            .explicit_image_uri_scheme(true)
            .enable_scroll_to_heading(true)
            .show_scrollable(
                self.id.with("body"),
                ui,
                &mut self.cache,
                &egui_commonmark::CommonMarkScrollOptions::default()
                    .viewport_cache(true)
                    .horizontal_scrolling(true),
                self.source.trim_start_matches('\u{feff}'),
            );
    }
    pub fn dialog(&mut self, ctx: &egui::Context) -> bool {
        let mut close = false;
        let response = egui::Modal::new(self.id)
            .frame(egui::Frame::window(&ctx.global_style()).inner_margin(18.))
            .show(ctx, |ui| {
                let screen = ctx.content_rect();
                ui.set_width((screen.width() - 90.).clamp(200., 920.));
                ui.horizontal(|ui| {
                    close = ui.button("关闭").clicked();
                    if ui.button("复制原文").clicked() {
                        ctx.copy_text(self.source.clone());
                    }
                    ui.add(egui::Label::new(egui::RichText::new(&self.title).heading()).truncate());
                });
                ui.separator();
                ui.set_height((screen.height() - 140.).clamp(120., 720.));
                let before = ctx.output(|out| out.commands.len());
                self.body(ui);
                filter_links(ui, before);
            });
        close || response.should_close()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn narrow_streaming_reply() {
        let ctx = egui::Context::default();
        let wide = "W".repeat(2048);
        let md = format!(
            "# 中文标题\n\n- [x] **完成**\n\n> 提示\n\n|角色|内容|\n|---|---|\n|甲|{wide}|\n\n```rust\n{wide}\n```"
        );
        for text in ["# 中文标题\n\n```rust\n", md.as_str(), md.as_str()] {
            ctx.run_ui(Default::default(), |ui| {
                ui.set_width(220.);
                show(ui, 1, text);
                assert!(ui.min_rect().width() <= 221., "{:?}", ui.min_rect());
                assert!(ui.min_rect().height() > 0.);
            })
            .drop_without_applying_deltas();
        }
    }
    #[test]
    fn local_document() {
        let mut reader = Reader::open(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../README.md")
                .as_path(),
        )
        .unwrap();
        let ctx = egui::Context::default();
        for _ in 0..3 {
            ctx.run_ui(Default::default(), |ui| {
                reader.dialog(ui.ctx());
            })
            .drop_without_applying_deltas();
        }
    }
    #[test]
    fn web_links_only() {
        for (url, allow) in [
            ("https://example.org", true),
            ("file:///local", false),
            ("aa://edit", false),
            ("../test", false),
        ] {
            assert_eq!(
                permitted(&OutputCommand::OpenUrl(egui::OpenUrl::new_tab(url))),
                allow
            );
        }
    }
}

mod help;
pub use help::HelpCenter;
