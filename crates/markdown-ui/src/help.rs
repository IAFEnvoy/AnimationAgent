use super::{Reader, permitted};
use egui::{Align, Layout, OutputCommand, ScrollArea, vec2};
use std::{fs, io, path::Path};

struct Page {
    reader: Reader,
    title: String,
    index: String,
}
#[derive(Default)]
pub struct HelpCenter {
    pages: Vec<Page>,
    current: usize,
    query: String,
    warning: String,
}
impl HelpCenter {
    pub fn open() -> Self {
        let result =
            std::env::current_exe().and_then(|exe| Self::load(&exe.with_file_name("docs")));
        result.unwrap_or_else(|err| Self {
            warning: format!("无法读取程序旁的 docs 目录：{err}"),
            ..Self::default()
        })
    }
    fn load(dir: &Path) -> io::Result<Self> {
        if dir.symlink_metadata()?.is_symlink() {
            return Err(io::Error::other("帮助目录不能是符号链接"));
        }
        let mut paths = Vec::new();
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if entry.file_type()?.is_file()
                && entry
                    .path()
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
            {
                paths.push(entry.path());
            }
        }
        paths.sort();
        let mut center = Self::default();
        let mut remaining = 8 * 1024 * 1024;
        let count = paths.len();
        for path in paths.into_iter().take(128) {
            if !fs::metadata(&path).is_ok_and(|m| m.len() <= remaining) {
                continue;
            }
            let Ok(reader) = Reader::open(&path) else {
                continue;
            };
            remaining = remaining.saturating_sub(reader.source.len() as u64);
            let text = reader.source.trim_start_matches('\u{feff}').trim();
            if text.is_empty() {
                continue;
            }
            let title = text
                .lines()
                .next()
                .and_then(|s| s.strip_prefix("# "))
                .unwrap_or(&reader.title)
                .chars()
                .take(100)
                .collect();
            center.pages.push(Page {
                title,
                index: text.to_lowercase(),
                reader,
            });
        }
        if count != center.pages.len() {
            center.warning = format!(
                "已跳过 {} 篇空白、超限或不可读的文档",
                count - center.pages.len()
            );
        }
        Ok(center)
    }
    fn find(&self, name: &str) -> Option<usize> {
        self.pages.iter().position(|p| p.reader.title == name)
    }
    fn refresh(&mut self) {
        let mut next = Self::open();
        next.query = std::mem::take(&mut self.query);
        next.current = self
            .pages
            .get(self.current)
            .and_then(|page| next.find(&page.reader.title))
            .unwrap_or(0);
        *self = next;
    }
    pub fn dialog(&mut self, ctx: &egui::Context) -> bool {
        let mut close = false;
        let response = egui::Modal::new(egui::Id::unique("aa-help"))
            .frame(egui::Frame::window(&ctx.global_style()).inner_margin(18.))
            .show(ctx, |ui| {
                let screen = ctx.content_rect();
                let w = (screen.width() - 80.).clamp(320., 1040.);
                let h = (screen.height() - 140.).clamp(150., 690.);
                ui.set_width(w);
                ui.horizontal(|ui| {
                    ui.heading("帮助中心");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close = ui.button("关闭").clicked();
                        if ui
                            .button("刷新")
                            .on_hover_text("重新读取程序目录下的 docs")
                            .clicked()
                        {
                            self.refresh();
                        }
                        if let Some(page) = self.pages.get(self.current)
                            && ui.button("复制原文").clicked()
                        {
                            ctx.copy_text(page.reader.source.clone());
                        }
                    });
                });
                ui.separator();
                if !self.warning.is_empty() {
                    ui.colored_label(ui.visuals().warn_fg_color, &self.warning);
                }
                if self.pages.is_empty() {
                    ui.label("请在程序旁的 docs 中放入 UTF-8 的 .md 文件并刷新。");
                    return;
                }
                self.columns(ui, w, h);
            });
        close || response.should_close()
    }
    fn columns(&mut self, ui: &mut egui::Ui, w: f32, h: f32) {
        let ctx = ui.ctx().clone();
        ui.horizontal_top(|ui| {
            let side = (w * 0.26).clamp(130., 240.);
            ui.allocate_ui_with_layout(vec2(side, h), Layout::top_down(Align::Min), |ui| {
                ui.set_width(side);
                ui.add(
                    egui::TextEdit::singleline(&mut self.query)
                        .hint_text("搜索标题和正文")
                        .desired_width(side),
                );
                ui.add_space(6.);
                let q = self.query.trim().to_lowercase();
                ScrollArea::vertical().id_salt("topics").show(ui, |ui| {
                    let mut found = false;
                    for (i, p) in self.pages.iter().enumerate() {
                        if !p.index.contains(&q) && !p.title.to_lowercase().contains(&q) {
                            continue;
                        }
                        found = true;
                        if ui
                            .add_sized(
                                [ui.available_width(), 32.],
                                egui::Button::selectable(i == self.current, &p.title).truncate(),
                            )
                            .on_hover_text(&p.title)
                            .clicked()
                        {
                            self.current = i;
                        }
                    }
                    if !found {
                        ui.weak("没有匹配的文章");
                        if ui.button("清空搜索").clicked() {
                            self.query.clear();
                        }
                    }
                });
            });
            ui.separator();
            let width = ui.available_width();
            ui.allocate_ui_with_layout(vec2(width, h), Layout::top_down(Align::Min), |ui| {
                ui.set_width(width);
                ui.set_height(h);
                ui.style_mut().interaction.selectable_labels = true;
                let before = ctx.output(|o| o.commands.len());
                self.pages[self.current].reader.body(ui);
                let mut jump = None;
                ctx.output_mut(|out| {
                    if out.commands.len() > before {
                        let added = out.commands.split_off(before);
                        for cmd in added {
                            if permitted(&cmd) {
                                out.commands.push(cmd)
                            } else if let OutputCommand::OpenUrl(url) = cmd {
                                jump = self.find(&url.url);
                            }
                        }
                    }
                });
                if let Some(i) = jump {
                    self.current = i;
                    self.query.clear();
                    ctx.request_repaint();
                }
            });
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shipped_topics() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/windows/help");
        let mut help = HelpCenter::load(&dir).unwrap();
        assert!(help.warning.is_empty());
        assert_eq!(help.pages[0].title, "快速入门");
        assert_eq!(help.find("../01-start.md"), None);
        assert!(
            help.pages[help.find("06-captions.md").unwrap()]
                .index
                .contains("毫秒")
        );
        let ctx = egui::Context::default();
        for i in 0..help.pages.len() {
            help.current = i;
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(1000., 640.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    help.dialog(ui.ctx());
                },
            )
            .drop_without_applying_deltas();
        }
    }
    #[test]
    fn partial_install() {
        let dir = std::env::temp_dir().join(format!("aa-help-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let good = dir.join("中文.md");
        let bad = dir.join("bad.md");
        fs::write(&good, "\u{feff}# 测试").unwrap();
        fs::write(&bad, [255]).unwrap();
        let help = HelpCenter::load(&dir).unwrap();
        assert_eq!(help.pages[0].title, "测试");
        assert!(!help.warning.is_empty());
        fs::remove_file(good).unwrap();
        fs::remove_file(bad).unwrap();
        fs::remove_dir(&dir).unwrap();
        assert!(HelpCenter::load(&dir).is_err());
    }
}
