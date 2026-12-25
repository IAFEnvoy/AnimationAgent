//! Independent source tabs. Project controls never receive shortcuts while it is active.
use super::*;
use aa_animate_core::{Edit, Editor};
use std::thread::JoinHandle;

#[derive(Default)]
struct Tab {
    mcp_status: super::mcp_status::Status,
    loading: Option<JoinHandle<Result<Box<Editor>>>>,
    editor: Option<Box<Editor>>,
    path: PathBuf,
    texture: Option<e::TextureHandle>,
    layer: Option<u64>,
    element: Option<u64>,
    notice: String,
    search: String,
    confirm: bool,
    rename: Option<(bool, u64, String)>,
    document: String,
    render_failed: bool,
    plan: String,
    proposal: Option<(u64, u32, Vec<Edit>)>,
}
impl Tab {
    pub(super) fn busy(&self) -> bool {
        self.loading.is_some()
    }
    pub(super) fn active(&self) -> bool {
        self.busy() || self.editor.is_some() || !self.path.as_os_str().is_empty()
    }
    pub(super) fn block_close(&mut self) -> bool {
        if self.busy() {
            return true;
        }
        if self.editor.as_ref().is_some_and(|e| e.view().is_dirty()) {
            self.confirm = true;
            return true;
        }
        false
    }
    pub(super) fn open(&mut self, path: PathBuf) -> Result<()> {
        ensure!(!self.busy() && self.editor.is_none(), "已有素材打开");
        let src = path.clone();
        let loading = std::thread::Builder::new()
            .name("aa-animate".into())
            .stack_size(8 << 20)
            .spawn(move || Editor::open(&src).map(Box::new))?;
        *self = Self {
            path,
            document: uid(),
            loading: Some(loading),
            ..Default::default()
        };
        Ok(())
    }
    fn save(editor: &mut Editor) -> Result<Option<PathBuf>> {
        let Some(mut path) = rfd::FileDialog::new()
            .set_title("另存新副本 · 不覆盖现有文件")
            .add_filter("AniCraft", &["anicraft"])
            .save_file()
        else {
            return Ok(None);
        };
        if path.extension().is_none() {
            path.set_extension("anicraft");
        }
        editor.save_copy(&path)?;
        Ok(Some(path))
    }
    pub(super) fn show(&mut self, ui: &mut Ui) {
        if self.loading.as_ref().is_some_and(|w| w.is_finished()) {
            let result = self
                .loading
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("素材线程异常退出")));
            match result {
                Ok(e) => self.editor = Some(e),
                Err(e) => self.notice = format!("{e:#}"),
            }
        }
        let Some(mut editor) = self.editor.take() else {
            e::CentralPanel::default().show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() * 0.3);
                    ui.heading("素材编辑");
                    if self.busy() {
                        ui.spinner();
                        ui.label("正在读取元件与图层…");
                        ui.ctx().request_repaint_after(Duration::from_millis(32));
                    } else {
                        ui.label(&self.notice);
                        ui.label("旧版 FLA 可能不支持素材编辑，可返回工程尝试原导入功能。");
                        if ui.button("重试").clicked()
                            && let Err(err) = self.open(self.path.clone())
                        {
                            self.notice = err.to_string()
                        }
                        if ui.button("返回").clicked() {
                            *self = Self::default();
                        }
                    }
                });
            });
            return;
        };
        match self.draw(ui, &mut editor) {
            Ok(true) => {
                *self = Self::default();
                ui.ctx().request_repaint();
                return;
            }
            Ok(false) => {}
            Err(err) => {
                self.notice = format!("{err:#}");
                ui.ctx().request_repaint();
            }
        }
        if self.texture.is_none() && !self.render_failed {
            ui.ctx().request_repaint();
        }
        self.editor = Some(editor);
    }
    fn changed(&mut self) {
        self.texture = None;
        self.render_failed = false;
        self.proposal = None;
        self.notice.clear();
    }
    fn navigate(&mut self) {
        self.changed();
        self.layer = None;
        self.element = None;
        self.rename = None;
    }
    fn draw(&mut self, ui: &mut Ui, editor: &mut Editor) -> Result<bool> {
        let mut close = false;
        e::Panel::top("source-header")
            .exact_size(40.)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| -> Result<()> {
                    if ui.button("关闭素材").clicked() {
                        if editor.view().is_dirty() {
                            self.confirm = true
                        } else {
                            close = true
                        }
                    }
                    ui.separator();
                    ui.strong("素材编辑");
                    if ui.button("另存副本…").clicked()
                        && let Some(p) = Self::save(editor)?
                    {
                        self.notice = format!("已保存 {}", p.display());
                    }
                    for (redo, can, label) in [
                        (false, editor.view().can_undo(), "撤销"),
                        (true, editor.view().can_redo(), "重做"),
                    ] {
                        if ui.add_enabled(can, e::Button::new(label)).clicked() {
                            editor.history(redo)?;
                            self.navigate();
                        }
                    }
                    if !editor.view().editing.is_empty() && ui.button("上一级").clicked() {
                        editor.exit()?;
                        self.navigate();
                    }
                    let dirty = if editor.view().is_dirty() { " *" } else { "" };
                    let file = self.path.file_name().unwrap_or_default().to_string_lossy();
                    let symbol = editor
                        .view()
                        .editing_symbol()
                        .and_then(|id| editor.view().doc.library.iter().find(|s| s.id == id))
                        .map(|s| s.name.as_str())
                        .unwrap_or("场景");
                    ui.add(e::Label::new(format!("{file}{dirty}  ›  {symbol}")).truncate());
                    Ok(())
                })
                .inner
            })
            .inner?;
        if close {
            return Ok(true);
        }
        if self.confirm {
            let mut save = false;
            e::Modal::new(e::Id::unique("source-close"))
                .frame(egui::Frame::window(&ui.ctx().global_style()))
                .show(ui.ctx(), |ui| {
                    ui.heading("素材有未保存的编辑");
                    ui.label("原始文件不会被覆盖。");
                    ui.horizontal(|ui| {
                        save = ui.button("保存副本并关闭").clicked();
                        close = ui.button("放弃编辑").clicked();
                        if ui.button("取消").clicked() {
                            self.confirm = false;
                        }
                    });
                    ui.label(&self.notice);
                });
            if save {
                close = Self::save(editor)?.is_some()
            }
            if close {
                return Ok(true);
            }
        }
        e::Panel::bottom("source-status")
            .exact_size(28.)
            .show(ui, |ui| {
                let message = if self.notice.is_empty() {
                    &editor.report
                } else {
                    &self.notice
                };
                ui.with_layout(e::Layout::right_to_left(e::Align::Center), |ui| {
                    self.mcp_status.button(ui, &self.path, true);
                    ui.with_layout(e::Layout::left_to_right(e::Align::Center), |ui| {
                        ui.add(e::Label::new(message).truncate())
                            .on_hover_text(message);
                    });
                });
            });
        e::Panel::bottom("source-frames")
            .default_size(176.)
            .size_range(105. ..=(ui.available_height() - 215.).max(105.))
            .resizable(true)
            .show(ui, |ui| {
                bounded_panel_content(ui, |ui| self.timeline(ui, editor))
            })
            .inner?;
        e::Panel::left("source-library")
            .default_size(228.)
            .size_range(175. ..=350.)
            .resizable(true)
            .show(ui, |ui| {
                bounded_panel_content(ui, |ui| self.library(ui, editor))
            })
            .inner?;
        e::Panel::right("source-inspector")
            .default_size(280.)
            .size_range(235. ..=370.)
            .resizable(true)
            .show(ui, |ui| {
                bounded_panel_content(ui, |ui| {
                    e::ScrollArea::vertical()
                        .show(ui, |ui| self.inspector(ui, editor))
                        .inner
                })
            })
            .inner?;
        e::CentralPanel::default()
            .frame(appearance::frame(INK, 12, 12))
            .show(ui, |ui| -> Result<()> {
                if self.texture.is_none() {
                    if self.render_failed && !ui.button("重新渲染").clicked() {
                        return Ok(());
                    }
                    self.render_failed = true;
                    let image = editor.render()?;
                    self.render_failed = false;
                    let color = e::ColorImage::from_rgba_unmultiplied(
                        [image.width as usize, image.height as usize],
                        &image.rgba,
                    );
                    self.texture = Some(ui.ctx().load_texture(
                        "source-stage",
                        color,
                        e::TextureOptions::LINEAR,
                    ));
                }
                if let Some(tex) = &self.texture {
                    let avail = ui.available_size();
                    let size = tex.resolution_vec2();
                    let scale = (avail.x / size.x).min(avail.y / size.y).max(0.001);
                    let r = Rect::from_center_size(
                        ui.available_rect_before_wrap().center(),
                        size * scale,
                    );
                    let response = ui.allocate_rect(r, Sense::click());
                    ui.painter().image(
                        tex.id(),
                        r,
                        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                        C::WHITE,
                    );
                    if response.clicked()
                        && let Some(pt) = response.interact_pointer_pos()
                    {
                        let uv = (pt - r.min) / r.size();
                        if let Some((layer, element)) = editor.hit(uv.x, uv.y) {
                            self.layer = Some(layer);
                            self.element = Some(element);
                            if response.double_clicked() {
                                editor.enter_instance(element)?;
                                self.navigate();
                            }
                        } else {
                            self.element = None;
                        }
                    }
                }
                Ok(())
            })
            .inner?;
        Ok(false)
    }
    fn library(&mut self, ui: &mut Ui, e: &mut Editor) -> Result<()> {
        ui.heading(format!("元件库 · {}", e.view().doc.library.len()));
        ui.weak("双击编辑元件 · 共享修改影响所有实例");
        ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("搜索元件"));
        let mut enter = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for symbol in &e.view().doc.library {
                if !symbol.name.contains(&self.search) {
                    continue;
                }
                ui.push_id(symbol.id.0, |ui| {
                    let r = ui.add(
                        egui::Button::selectable(
                            e.view().editing_symbol() == Some(symbol.id),
                            &symbol.name,
                        )
                        .truncate(),
                    );
                    if r.double_clicked() {
                        enter = Some(symbol.id.0);
                    }
                    if r.clicked() {
                        self.rename = Some((true, symbol.id.0, symbol.name.clone()));
                    }
                });
            }
        });
        if let Some(id) = enter {
            e.enter(id)?;
            self.navigate();
        }
        Ok(())
    }
    fn timeline(&mut self, ui: &mut Ui, e: &mut Editor) -> Result<()> {
        let count = e.view().frame_count().max(1);
        let mut f = e.view().frame + 1;
        let mut op = None;
        ui.horizontal(|ui| {
            ui.strong("局部时间轴");
            if ui.button("上一帧").clicked() {
                f = f.saturating_sub(1).max(1)
            }
            ui.add(egui::DragValue::new(&mut f).range(1..=count));
            ui.label(format!("/ {count}"));
            if ui.button("下一帧").clicked() {
                f = (f + 1).min(count);
            }
            for (insert, label) in [(true, "插入关键帧"), (false, "清除关键帧")] {
                if let Some(layer) = self.layer
                    && ui.button(label).clicked()
                {
                    op = Some(Edit::Key {
                        layer,
                        frame: f - 1,
                        insert,
                    });
                }
            }
        });
        let layer_width = 170.;
        let dx = 16.;
        egui::ScrollArea::both().show(ui, |ui| {
            let layers = &e.view().timeline().layers;
            let (r, response) = ui.allocate_exact_size(
                vec2(
                    layer_width + count as f32 * dx,
                    24. * (layers.len() + 1) as f32,
                ),
                Sense::click_and_drag(),
            );
            let paint = ui.painter_at(r);
            let clip = ui.clip_rect();
            let x0 = r.left() + layer_width;
            let first = ((clip.left() - x0) / dx).max(0.) as u32;
            let end = (((clip.right() - x0) / dx).max(0.) as u32 + 1).min(count);
            for j in first..end {
                let x = x0 + dx * j as f32;
                paint.vline(x, r.y_range(), Stroke::new(1., appearance::LINE));
                if j == 0 || (j + 1) % 5 == 0 {
                    paint.text(
                        pos2(x, r.top() + 2.),
                        egui::Align2::LEFT_TOP,
                        (j + 1).to_string(),
                        egui::FontId::monospace(11.),
                        appearance::MUTED,
                    );
                }
            }
            if (response.clicked() || response.dragged())
                && let Some(pos) = response.interact_pointer_pos()
            {
                if pos.x >= x0 {
                    f = (((pos.x - x0) / dx) as u32 + 1).min(count);
                }
                let row = ((pos.y - r.top()) / 24.) as usize;
                if row > 0
                    && let Some(l) = layers.get(row - 1)
                {
                    self.layer = Some(l.id.0);
                    self.element = None;
                    self.rename = Some((false, l.id.0, l.name.clone()));
                    if response.clicked() && pos.x < r.left() + 28. {
                        op = Some(Edit::Visible {
                            layer: l.id.0,
                            on: !l.visible,
                        });
                    }
                }
            }
            for (i, l) in layers.iter().enumerate() {
                let y = r.top() + (i + 1) as f32 * 24.;
                if y + 24. < clip.top() || y > clip.bottom() {
                    continue;
                }
                if self.layer == Some(l.id.0) {
                    paint.rect_filled(
                        Rect::from_min_size(pos2(r.left(), y), vec2(r.width(), 23.)),
                        0.,
                        C::from_rgb(46, 68, 92),
                    );
                }
                let name = format!("{}   {}", if l.visible { "●" } else { "○" }, l.name);
                paint
                    .with_clip_rect(Rect::from_min_max(pos2(r.left(), y), pos2(x0, y + 24.)))
                    .text(
                        pos2(r.left() + 4., y + 12.),
                        egui::Align2::LEFT_CENTER,
                        name,
                        egui::FontId::proportional(13.),
                        C::WHITE,
                    );
                for k in &l.keyframes {
                    if (first..end).contains(&k.start) {
                        paint.circle_filled(
                            pos2(x0 + (k.start as f32 + 0.5) * dx, y + 12.),
                            3.,
                            appearance::ACCENT,
                        );
                    }
                }
            }
            paint.vline(
                x0 + (f as f32 - 0.5) * dx,
                r.y_range(),
                Stroke::new(2., C::from_rgb(255, 121, 109)),
            );
        });
        if f != e.view().frame + 1 {
            e.frame(f - 1);
            self.element = None;
            self.changed();
        }
        if let Some(edit) = op {
            e.apply(e.revision(), &[edit])?;
            self.changed();
        }
        Ok(())
    }
    fn inspector(&mut self, ui: &mut Ui, e: &mut Editor) -> Result<()> {
        let mut edit = None;
        ui.heading("属性");
        ui.weak("编辑工作副本 · 不写回 FLA / XFL");
        ui.separator();
        if let Some((symbol, id, name)) = &mut self.rename {
            ui.label(if *symbol {
                "元件名称"
            } else {
                "图层名称"
            });
            ui.text_edit_singleline(name);
            if ui.button("应用名称").clicked() {
                edit = Some(if *symbol {
                    Edit::RenameSymbol {
                        symbol: *id,
                        name: name.clone(),
                    }
                } else {
                    Edit::RenameLayer {
                        layer: *id,
                        name: name.clone(),
                    }
                });
            }
        }
        if let Some(l) = e
            .view()
            .timeline()
            .layers
            .iter()
            .find(|l| Some(l.id.0) == self.layer)
        {
            ui.separator();
            ui.strong(&l.name);
            let mut on = l.visible;
            if ui.checkbox(&mut on, "显示图层").changed() {
                edit = Some(Edit::Visible { layer: l.id.0, on });
            }
            if l.locked {
                ui.weak("图层已锁定");
            }
            if let Some(k) = l.keyframe_at(e.view().frame) {
                ui.label(format!("本帧元素 · {}", k.elements.len()));
                egui::ScrollArea::vertical()
                    .id_salt("element-picker")
                    .max_height(114.)
                    .show_rows(ui, 20., k.elements.len(), |ui, rows| {
                        for i in rows {
                            let el = &k.elements[i];
                            ui.selectable_value(
                                &mut self.element,
                                Some(el.id.0),
                                format!("#{}  {}", el.id.0, el.name),
                            );
                        }
                    });
                if let Some(el) = k.elements.iter().find(|v| Some(v.id.0) == self.element) {
                    let d = el.transform.decompose();
                    let mut values = [d.tx, d.ty, d.sx, d.sy, d.rotation.to_degrees()];
                    let mut changed = false;
                    egui::Grid::new("source-transform")
                        .num_columns(2)
                        .show(ui, |ui| {
                            for (i, (label, v)) in ["X", "Y", "缩放 X", "缩放 Y", "旋转 °"]
                                .iter()
                                .zip(&mut values)
                                .enumerate()
                            {
                                ui.label(*label);
                                changed |= ui
                                    .add_enabled(
                                        !l.locked,
                                        egui::DragValue::new(v).speed(if i == 2 || i == 3 {
                                            0.01
                                        } else {
                                            0.5
                                        }),
                                    )
                                    .changed();
                                ui.end_row();
                            }
                        });
                    if changed {
                        let [x, y, sx, sy, rotation] = values;
                        edit = Some(Edit::Transform {
                            element: el.id.0,
                            x,
                            y,
                            sx,
                            sy,
                            rotation,
                        });
                    }
                    ui.menu_button("替换为元件…", |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(220.)
                            .show(ui, |ui| {
                                for symbol in &e.view().doc.library {
                                    if ui.button(&symbol.name).clicked() {
                                        edit = Some(Edit::Swap {
                                            element: el.id.0,
                                            symbol: symbol.id.0,
                                        });
                                        ui.close();
                                    }
                                }
                            });
                    });
                }
            }
        } else {
            ui.weak("选择时间轴图层或点击舞台元素；双击实例进入内部。");
        }
        if let Some(edit) = edit {
            e.apply(e.revision(), &[edit])?;
            self.changed();
        }
        ui.separator();
        ui.collapsing("Agent · 审核批量编辑", |ui| -> Result<()> {
            ui.weak("只在当前时间轴执行，元件修改影响共享实例。快照包含素材名称和 ID。");
            if ui.button("复制当前快照").clicked() {
                let mut snapshot = e.snapshot();
                snapshot["document"] = self.document.clone().into();
                ui.ctx().copy_text(snapshot.to_string());
            }
            if ui
                .add(
                    egui::TextEdit::multiline(&mut self.plan)
                        .hint_text("粘贴包含 document、revision、frame 和 edits 的 JSON"),
                )
                .changed()
            {
                self.proposal = None;
            }
            if ui.button("检查操作列表").clicked() {
                self.proposal = None;
                #[derive(serde::Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Plan {
                    document: String,
                    revision: u64,
                    frame: u32,
                    edits: Vec<Edit>,
                }
                let v: Plan = serde_json::from_str(&self.plan)?;
                ensure!(
                    v.document == self.document,
                    "素材会话已变化，请重新复制快照"
                );
                ensure!(
                    v.revision == e.revision() && v.frame == e.view().frame,
                    "版本或帧已改变"
                );
                let edits: Vec<Edit> = v.edits;
                ensure!((1..=128).contains(&edits.len()), "需要 1 至 128 个操作");
                self.proposal = Some((e.revision(), e.view().frame, edits));
            }
            if let Some((rev, f, ops)) = &self.proposal {
                for op in ops {
                    ui.label(format!("{op:?}"));
                }
                if ui.button("确认应用 · 可一次撤销").clicked() {
                    ensure!(*f == e.view().frame, "请更新帧");
                    e.apply(*rev, ops)?;
                    self.changed();
                }
            }
            Ok(())
        })
        .body_returned
        .transpose()?;
        Ok(())
    }
}
#[derive(Default)]
pub(super) struct Source {
    tabs: Vec<Tab>,
    selected: Option<usize>,
}
impl Source {
    pub(super) fn http_status(&mut self, path: &Path) -> Option<&mut super::mcp_status::Status> {
        let tab = self.tabs.get_mut(self.selected?)?;
        (tab.editor.is_some() && tab.path == path).then_some(&mut tab.mcp_status)
    }
    pub(super) fn poll_http(&mut self) {
        for tab in &mut self.tabs {
            let Some(server) = tab.mcp_status.server.take() else {
                continue;
            };
            server.drain(|name, args| {
                ensure!(!tab.confirm, "请先处理关闭确认");
                let e = tab.editor.as_mut().context("素材尚未就绪")?;
                let result = crate::mcp::source::execute(e, &tab.document, &tab.path, name, args)?;
                if name == "save_source_copy" {
                    tab.notice = format!("MCP 已保存 {}", result["copy"]);
                } else if name != "read_source" {
                    tab.navigate();
                }
                Ok(result)
            });
            tab.mcp_status.server = Some(server);
        }
    }

    pub(super) fn active(&self) -> bool {
        self.selected.is_some()
    }
    pub(super) fn busy(&self) -> bool {
        self.tabs.iter().any(Tab::busy)
    }
    pub(super) fn open(&mut self, path: PathBuf) -> Result<()> {
        if let Some(i) = self.tabs.iter().position(|t| t.path == path) {
            self.selected = Some(i);
            return Ok(());
        }
        let mut tab = Tab::default();
        tab.open(path)?;
        self.selected = Some(self.tabs.len());
        self.tabs.push(tab);
        Ok(())
    }
    pub(super) fn dirty(&self) -> bool {
        self.tabs
            .iter()
            .any(|tab| tab.editor.as_ref().is_some_and(|e| e.view().is_dirty()))
    }
    pub(super) fn block_close(&mut self) -> bool {
        if let Some(i) = self.tabs.iter_mut().position(Tab::block_close) {
            self.selected = Some(i);
            true
        } else {
            false
        }
    }
    fn show(&mut self, ui: &mut Ui) {
        let Some(i) = self.selected else { return };
        let tab = &mut self.tabs[i];
        ui.push_id(&tab.document.clone(), |ui| tab.show(ui));
        if !tab.active() {
            self.tabs.remove(i);
            self.selected = self.tabs.len().checked_sub(1).map(|last| last.min(i));
            ui.ctx().request_repaint();
        }
    }
}
impl Studio {
    pub(super) fn source_tabs(&mut self, ui: &mut Ui) -> Result<bool> {
        if self.source_editor.tabs.is_empty() && self.doc.p.is_null() {
            return Ok(false);
        }
        let mut open = false;
        let available = !self.chat.busy() && self.worker.is_none() && self.importing.is_none();
        let src = &mut self.source_editor;
        let old = src.selected;
        e::Panel::top("source-tabs")
            .exact_size(workspace_layout::DOCUMENT_BAR_HEIGHT)
            .frame(appearance::frame(appearance::SURFACE, 10, 3))
            .show(ui, |ui| {
                ui.add_enabled_ui(
                    available && !src.busy() && !src.tabs.iter().any(|t| t.confirm),
                    |ui| {
                        ui.horizontal(|ui| {
                            if ui
                                .selectable_label(src.selected.is_none(), "主工程")
                                .clicked()
                            {
                                src.selected = None;
                            }
                            open = ui.button("＋ 打开素材").clicked();
                            e::ScrollArea::horizontal()
                                .scroll_bar_visibility(
                                    e::scroll_area::ScrollBarVisibility::AlwaysHidden,
                                )
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        for (i, t) in src.tabs.iter().enumerate() {
                                            let dirty = if t
                                                .editor
                                                .as_ref()
                                                .is_some_and(|x| x.view().is_dirty())
                                            {
                                                " *"
                                            } else {
                                                ""
                                            };
                                            let name = t
                                                .path
                                                .file_name()
                                                .unwrap_or_default()
                                                .to_string_lossy();
                                            if ui
                                                .selectable_label(
                                                    src.selected == Some(i),
                                                    format!("{name}{dirty}"),
                                                )
                                                .on_hover_text(t.path.display().to_string())
                                                .clicked()
                                            {
                                                src.selected = Some(i);
                                            }
                                        }
                                    });
                                });
                        });
                    },
                );
            });
        if old != src.selected {
            self.stop();
            ui.ctx().request_repaint();
        }
        if open {
            self.pick_source(false)?;
        }
        if self.source_editor.active() {
            self.source_editor.show(ui);
            return Ok(true);
        }
        Ok(false)
    }
}

impl Studio {
    pub(super) fn pick_source(&mut self, folder: bool) -> Result<()> {
        let dialog = rfd::FileDialog::new();
        let path = if folder {
            dialog.pick_folder()
        } else {
            dialog
                .add_filter("动画素材", &["fla", "xfl", "anicraft"])
                .pick_file()
        };
        if let Some(path) = path {
            self.doc.save()?;
            self.stop();
            self.source_editor.open(path)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dirty_background_tab_blocks_exit_and_reopens_without_duplication() -> Result<()> {
        let dir = tempfile::tempdir()?;
        std::fs::write(
            dir.path().join("DOMDocument.xml"),
            r#"<DOMDocument xmlns="http://ns.adobe.com/xfl/2008/" width="320" height="180"><timelines><DOMTimeline name="Scene"><layers><DOMLayer name="A"><frames><DOMFrame index="0"><elements/></DOMFrame></frames></DOMLayer></layers></DOMTimeline></timelines></DOMDocument>"#,
        )?;
        let mut src = Source::default();
        let mut editor = Editor::open(dir.path())?;
        let layer = editor.view().timeline().layers[0].id.0;
        editor.apply(
            0,
            &[Edit::RenameLayer {
                layer,
                name: "Changed".into(),
            }],
        )?;
        src.tabs.push(Tab {
            path: dir.path().to_owned(),
            editor: Some(Box::new(editor)),
            ..Default::default()
        });
        src.tabs.push(Tab::default());
        assert!(src.block_close());
        assert_eq!(src.selected, Some(0));
        assert!(src.tabs[0].confirm);
        src.open(dir.path().to_owned())?;
        assert_eq!(src.tabs.len(), 2);
        Ok(())
    }
}
