use super::*;
mod resources;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Tool {
    Assets,
    Record,
    Beats,
    Camera,
    Frames,
}
impl Tool {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Assets => "工程素材管理",
            Self::Record => "舞台动作录制",
            Self::Camera => "台词自动运镜",
            Self::Beats => "音频节拍检测",
            Self::Frames => "视频补帧",
        }
    }
}
impl Studio {
    pub(super) fn production_window(&mut self, ui: &Ui) {
        if self.doc.p.is_null() {
            self.production = None;
        }
        if self.production != Some(Tool::Record) && self.motion_capture.armed {
            self.motion_capture.cancel();
        }
        let Some(tool) = self.production else { return };
        let mut open = true;
        let size = match tool {
            Tool::Assets => [790., 480.],
            Tool::Record => [330., 205.],
            _ => [470., 340.],
        };
        e::Window::new(tool.title())
            .open(&mut open)
            .default_size(size)
            .max_size(ui.ctx().content_rect().size() * 0.94)
            .vscroll(true)
            .show(ui.ctx(), |ui| {
                if !self.can_run_commands() || self.source_editor.active() {
                    ui.disable();
                }
                match tool {
                    Tool::Assets => {
                        if resources::tab(ui) {
                            resources::show(ui, &mut self.doc);
                        } else {
                            self.manager.show(ui, &mut self.doc);
                        }
                    }
                    Tool::Record => self.motion_capture.show(ui, &mut self.doc),
                    Tool::Camera => speaker_camera::show(ui, &mut self.doc),
                    Tool::Beats => beats::show(ui, &mut self.doc),
                    Tool::Frames => interpolate::show(ui, &mut self.doc, &mut self.models),
                }
            });
        if !open {
            self.production = None;
            if tool == Tool::Record {
                self.motion_capture.cancel();
            }
        }
    }
}
