use super::{tool_icons::ToolIcon as I, *};
impl Studio {
    pub(super) fn tool_column(&mut self, ui: &mut Ui) -> Result<()> {
        e::Panel::left("stage-tools")
            .exact_size(workspace_layout::TOOL_COLUMN_WIDTH)
            .resizable(false)
            .frame(appearance::frame(appearance::CHROME, 4, 4))
            .show(ui, |ui| {
                if self.chat.busy() || self.doc.scene().is_null() {
                    ui.disable();
                }
                e::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| -> Result<()> {
                        ui.spacing_mut().item_spacing.y = 2.;
                        for icon in [
                            I::Select,
                            I::Hand,
                            I::Text,
                            I::Rectangle,
                            I::Ellipse,
                            I::Mask,
                            I::Group,
                            I::Ungroup,
                            I::Camera,
                            I::ZoomIn,
                            I::ZoomOut,
                            I::FitStage,
                            I::Grid,
                        ] {
                            if matches!(icon, I::Text | I::Group | I::ZoomIn) {
                                ui.separator();
                            }
                            let active = match icon {
                                I::Select => !self.workspace.hand,
                                I::Hand => self.workspace.hand,
                                I::Grid => self.workspace.grid,
                                _ => false,
                            };
                            let enabled = self.tool_enabled(icon);
                            let clicked = ui
                                .push_id(icon.id(), |ui| {
                                    let label = match icon {
                                        I::Camera => "镜头与场景设置",
                                        I::Select => "选择与变换 · Ctrl 多选",
                                        I::Hand => "平移 · 拖动画布",
                                        I::Grid => "构图网格（不导出）",
                                        _ => icon.label(),
                                    };
                                    let r = ui
                                        .add_enabled(
                                            enabled,
                                            e::Button::new("")
                                                .min_size(vec2(32., 30.))
                                                .selected(active)
                                                .frame_when_inactive(active),
                                        )
                                        .on_hover_text(label);
                                    icon.paint(
                                        ui.painter(),
                                        Rect::from_center_size(r.rect.center(), vec2(22., 22.)),
                                        if !r.enabled() {
                                            appearance::MUTED.gamma_multiply(0.4)
                                        } else if active || r.hovered() {
                                            appearance::ACCENT
                                        } else {
                                            ui.visuals().text_color()
                                        },
                                    );
                                    r.clicked()
                                })
                                .inner;
                            if !clicked {
                                continue;
                            }
                            self.run_tool(icon)?;
                        }
                        Ok(())
                    })
                    .inner
            })
            .inner
    }
    pub(super) fn tool_enabled(&self, icon: I) -> bool {
        if self.doc.scene().is_null() || self.chat.busy() {
            return false;
        }
        match icon {
            I::Group => self.group.len() > 1,
            I::Ungroup => self
                .doc
                .selected()
                .is_some_and(|i| self.doc.objs()[i]["type"] == "composite"),
            _ => true,
        }
    }
    pub(super) fn run_tool(&mut self, icon: I) -> Result<()> {
        match icon {
            I::Select | I::Hand => {
                self.workspace.hand = icon == I::Hand;
                self.path_editor = None;
                self.drag = None;
            }
            I::ZoomIn => self.zoom = (self.zoom * 1.2).min(6.),
            I::ZoomOut => self.zoom = (self.zoom / 1.2).max(0.25),
            I::FitStage => self.fit_canvas(),
            I::Grid => self.workspace.grid = !self.workspace.grid,
            _ => {
                self.stop();
                self.workspace.hand = false;
                self.path_editor = None;
                self.setup = true;
                match icon {
                    I::Camera => self.doc.object.clear(),
                    I::Group => {
                        self.doc
                            .group(&self.group.iter().cloned().collect::<Vec<_>>())?;
                        self.group.clear();
                    }
                    I::Ungroup => {
                        if let Some(i) = self.doc.selected() {
                            self.doc.ungroup(i)?;
                            self.group.clear();
                        }
                    }
                    I::Text | I::Mask | I::Rectangle | I::Ellipse => {
                        let kind = match icon {
                            I::Text => "text",
                            I::Mask => "mask",
                            _ => "prop",
                        };
                        let mut obj = self.doc.make(kind, icon.label());
                        if icon == I::Text {
                            obj["content"] = json!("输入文字");
                        }
                        if kind == "prop" {
                            obj["color"] = json!("#84c2ff");
                            if icon == I::Ellipse {
                                obj["shape"] = json!("ellipse");
                            }
                        }
                        self.doc.insert(obj);
                    }
                    _ => unreachable!(),
                }
                self.workspace.request(PanelId::Properties);
            }
        }
        Ok(())
    }
}
