use super::*;
use std::collections::HashSet;

pub(super) const LABELS: [&str; 5] = ["剧本", "动作", "音频", "口型", "字幕"];
#[derive(Clone)]
pub(super) struct ViewState {
    pub zoom: f32,
    pub follow: bool,
    folded: [bool; 5],
    pub hidden: HashSet<String>,
}
impl Default for ViewState {
    fn default() -> Self {
        Self {
            zoom: 1.,
            follow: true,
            folded: [false; 5],
            hidden: HashSet::new(),
        }
    }
}
impl ViewState {
    pub fn center_offset(&self, width: f32, fraction: f32) -> f32 {
        let span = (width - 72.).max(1.);
        (span * (fraction * self.zoom - 0.5)).clamp(0., span * (self.zoom - 1.))
    }
    pub fn rows(&self, lips: bool, captions: bool) -> [Option<f32>; 5] {
        let mut next = 20.;
        std::array::from_fn(|i| {
            if self.folded[i] || (i == 3 && !lips) || (i == 4 && !captions) {
                return None;
            }
            next += 28.;
            Some(next - 28.)
        })
    }
    pub fn controls(&mut self, ui: &mut Ui, studio: &mut Studio, videos: &[usize]) {
        ui.horizontal_wrapped(|ui| {
            if ui.small_button("−").clicked() {
                self.zoom = (self.zoom / 2.).max(1.);
            }
            if ui.small_button("＋").clicked() {
                self.zoom = (self.zoom * 2.).min(64.);
            }
            if ui
                .small_button(format!("{:.1}× · 适配", self.zoom))
                .on_hover_text("恢复完整时间轴；Ctrl + 滚轮缩放，Shift + 滚轮横向滚动")
                .clicked()
            {
                self.zoom = 1.;
            }
            ui.menu_button("轨道", |ui| {
                ui.checkbox(&mut self.follow, "播放时跟随播放头");
                if ui.button("全部展开").clicked() {
                    self.folded.fill(false);
                    self.hidden.clear();
                }
                for (label, folded) in LABELS.iter().zip(&mut self.folded) {
                    let mut visible = !*folded;
                    if ui.checkbox(&mut visible, *label).changed() {
                        *folded = !visible;
                    }
                }
                if !videos.is_empty() {
                    ui.separator();
                }
                for &i in videos {
                    let object = &studio.doc.objs()[i];
                    let id = st(object, "id");
                    let mut visible = !self.hidden.contains(id);
                    if ui
                        .checkbox(
                            &mut visible,
                            format!("视频 {} · {}", i + 1, st(object, "name")),
                        )
                        .changed()
                    {
                        if visible {
                            self.hidden.remove(id);
                        } else {
                            self.hidden.insert(id.to_owned());
                        }
                    }
                }
            });
            edits::controls(ui, studio);
            let label = if studio.tools.range.enabled {
                "I–O 循环中"
            } else {
                "区间 I/O"
            };
            ui.menu_button(label, |ui| studio.range_menu(ui));
        });
    }
}
#[test]
fn folded_rows_compact_without_reserving_absent_tracks() {
    let mut view = ViewState::default();
    view.folded[1] = true;
    assert_eq!(
        view.rows(false, true),
        [Some(20.), None, Some(48.), None, Some(76.)]
    );
    view.folded.fill(true);
    assert_eq!(view.rows(true, true), [None; 5]);
}
#[test]
fn zoom_centers_playhead_and_clamps_at_edges() {
    let mut view = ViewState::default();
    assert_eq!(view.center_offset(172., 1.), 0.);
    view.zoom = 4.;
    assert_eq!(view.center_offset(172., 0.), 0.);
    assert_eq!(view.center_offset(172., 0.5), 150.);
    assert_eq!(view.center_offset(172., 1.), 300.);
}
