use super::*;
use crate::engine::video_overlay as video;

#[derive(Default)]
pub(super) struct Preview {
    key: String,
    pending: Option<mpsc::Receiver<Result<video::Art>>>,
    art: video::Art,
    textures: Vec<Option<e::TextureHandle>>,
    error: String,
}

impl Preview {
    pub(super) fn update(&mut self, ctx: &e::Context, doc: &Document, gpu: &Renderer) {
        let key = video::asset_key(doc.root(), &doc.p);
        if key != self.key {
            // Finish the in-flight job before replacing it; rapid changes never queue
            // a new GPU sprite-render worker for every edited character.
            if self
                .pending
                .as_ref()
                .is_some_and(|rx| matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)))
            {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
                return;
            }
            self.key = key;
            self.pending = None;
            self.art = Default::default();
            self.textures.clear();
            self.error.clear();
            if !self.key.is_empty() {
                let p = doc.p.clone();
                let root = doc.root().to_owned();
                let devices = (gpu.device.clone(), gpu.queue.clone());
                let (tx, rx) = mpsc::channel();
                self.pending = Some(rx);
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(video::Art::prepare(&root, &p, Some(devices)));
                    ctx.request_repaint();
                });
            }
        }
        if let Some(rx) = &self.pending {
            let result = match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return,
                Err(_) => Err(anyhow::anyhow!("视频叠加预览已中断")),
                Ok(r) => r,
            };
            self.pending = None;
            match result {
                Ok(art) => {
                    self.textures.resize_with(art.sprites.len(), || None);
                    self.art = art;
                }
                Err(e) => self.error = format!("{e:#}"),
            }
        }
    }

    pub(super) fn paint(
        &mut self,
        ctx: &e::Context,
        painter: &e::Painter,
        rect: Rect,
        p: &V,
        clock: &video::Clock,
    ) {
        for layer in video::layout(p, &self.art, (rect.width(), rect.height()), clock) {
            let [x, y, w, h] = layer.bounds;
            let target = Rect::from_min_size(rect.min + vec2(x, y), vec2(w, h));
            let [r, g, b, a] = layer.color;
            let color = C::from_rgba_unmultiplied(r, g, b, a);
            if let Some(id) = layer.sprite {
                let tex = self.textures[id].get_or_insert_with(|| {
                    let img = &self.art.sprites[id];
                    ctx.load_texture(
                        "video-overlay",
                        e::ColorImage::from_rgba_unmultiplied(
                            [img.width() as usize, img.height() as usize],
                            img.as_raw(),
                        ),
                        e::TextureOptions::LINEAR,
                    )
                });
                painter.image(
                    tex.id(),
                    target,
                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                    color,
                );
            } else {
                painter.rect_filled(target, 0., color);
            }
        }
    }
    pub(super) fn issue(&self) -> &str {
        &self.error
    }
}

fn toggle_value(ui: &mut Ui, v: &mut V, key: &str, label: &str) {
    let mut enabled = v[key] == true;
    if ui.checkbox(&mut enabled, label).changed() {
        v[key] = json!(enabled);
    }
}
fn choose(ui: &mut Ui, v: &mut V, key: &str, entries: &[(&str, &str)]) {
    let selected = st(v, key);
    let label = entries.iter().find(|e| e.0 == selected).map_or_else(
        || {
            if selected.is_empty() {
                entries[0].1
            } else {
                "素材已缺失"
            }
        },
        |e| e.1,
    );
    let mut value = None;
    e::ComboBox::from_id_salt(key)
        .width(188.)
        .truncate()
        .selected_text(label)
        .show_ui(ui, |ui| {
            for (i, (id, label)) in entries.iter().enumerate() {
                if ui
                    .selectable_label(*id == selected || (selected.is_empty() && i == 0), *label)
                    .clicked()
                {
                    value = Some(*id);
                }
            }
        });
    if let Some(id) = value {
        v[key] = json!(id);
    }
}
fn slider(
    ui: &mut Ui,
    v: &mut V,
    key: &str,
    label: &str,
    default: f32,
    range: std::ops::RangeInclusive<f32>,
) {
    let mut value = n(v, key, default);
    if ui
        .add(e::Slider::new(&mut value, range).text(label))
        .changed()
    {
        v[key] = json!(value);
    }
}
fn rgb_button(ui: &mut Ui, v: &mut V, key: &str, label: &str, default: [u8; 3]) {
    let mut c = if v[key].is_string() {
        let c = crate::render::rgb(st(v, key));
        [
            (c[0] * 255.) as u8,
            (c[1] * 255.) as u8,
            (c[2] * 255.) as u8,
        ]
    } else {
        default
    };
    ui.label(label);
    if ui.color_edit_button_srgb(&mut c).changed() {
        v[key] = json!(format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]));
    }
}
fn pick_image(ui: &mut Ui, v: &mut V, root: &Path) -> Result<()> {
    ui.horizontal_wrapped(|ui| -> Result<()> {
        if ui.button("选择图片…").clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("图片", &["png", "webp", "jpeg", "jpg"])
                .pick_file()
        {
            v["url"] = json!(crate::package::relative(root, &path)?);
        }
        let label = Path::new(st(v, "url"))
            .file_name()
            .and_then(|p| p.to_str())
            .unwrap_or("未选择");
        ui.add(e::Label::new(label).truncate())
            .on_hover_text(st(v, "url"));
        Ok(())
    })
    .inner
}

impl Studio {
    pub(super) fn video_overlay_dialog(&mut self, ui: &Ui) -> bool {
        let Some(mut draft) = self.video_overlay_draft.take() else {
            return false;
        };
        let mut apply = false;
        let mut cancel = false;
        let dialog = e::Modal::new(e::Id::unique("video-overlays")).show(ui.ctx(), |ui| {
            ui.set_width(410.);
            ui.heading("视频叠加层");
            ui.weak("设置随工程保存，作用于每集的舞台预览和视频导出。");
            ui.separator();
            e::ScrollArea::vertical()
                .max_height((ui.ctx().content_rect().height() - 150.).max(120.))
                .show(ui, |ui| -> Result<()> {
                    ui.push_id("watermark", |ui| -> Result<()> {
                        let v = &mut draft["watermark"];
                        toggle_value(ui, v, "enabled", "显示视频水印");
                        if v["enabled"] != true {
                            return Ok(());
                        }
                        ui.horizontal(|ui| {
                            choose(ui, v, "kind", &[("text", "文字"), ("image", "图片")]);
                            choose(
                                ui,
                                v,
                                "motion",
                                &[("fixed", "右下角固定"), ("bounce", "全画面游走")],
                            );
                        });
                        if v["kind"] == "image" {
                            pick_image(ui, v, self.doc.root())?;
                        } else {
                            super::inspector::font_picker(ui, v);
                            let mut text =
                                v["text"].as_str().unwrap_or("AnimationAgent").to_owned();
                            if ui
                                .add(
                                    e::TextEdit::singleline(&mut text)
                                        .char_limit(80)
                                        .hint_text("水印文字"),
                                )
                                .changed()
                                || v["text"].is_null()
                            {
                                v["text"] = json!(text);
                            }
                        }
                        slider(ui, v, "opacity", "不透明度 %", 50., 0.0..=100.);
                        slider(ui, v, "size", "高度 %", 6., 1.0..=40.);
                        if v["motion"] == "bounce" {
                            slider(ui, v, "speed", "速度 · 短边 %/秒", 14., 1.0..=100.);
                        }
                        Ok(())
                    })
                    .inner?;
                    ui.separator();
                    ui.push_id("progress", |ui| -> Result<()> {
                        let v = &mut draft["progress"];
                        toggle_value(ui, v, "enabled", "显示底部角色进度条");
                        if v["enabled"] != true {
                            return Ok(());
                        }
                        choose(
                            ui,
                            v,
                            "kind",
                            &[
                                ("simple", "默认游标"),
                                ("image", "图片游标"),
                                ("model", "人物模型"),
                            ],
                        );
                        if v["kind"] == "image" {
                            pick_image(ui, v, self.doc.root())?;
                        }
                        if v["kind"] == "model" {
                            let mut labels = vec![("", "选择模型")];
                            for model in arr(&self.doc.p, "compositeCharacters") {
                                let id = st(model, "id");
                                let name = st(model, "name");
                                if !id.is_empty() {
                                    labels.push((id, if name.is_empty() { id } else { name }));
                                }
                            }
                            let before = v["model"].clone();
                            choose(ui, v, "model", &labels);
                            if before != v["model"] {
                                v["animation"] = V::Null;
                            }
                            let model = video::template(&self.doc.p, st(v, "model"));
                            let names = video::animation_names(model);
                            let list = std::iter::once(("", "静止姿态"))
                                .chain(names.iter().map(|s| (s.as_str(), s.as_str())))
                                .collect::<Vec<_>>();
                            choose(ui, v, "animation", &list);
                            if !st(v, "animation").is_empty() {
                                slider(ui, v, "cycleMs", "循环时长 ms", 1000., 200.0..=3000.);
                            }
                        }
                        slider(ui, v, "band", "角色与字幕预留区 %", 10., 3.0..=25.);
                        slider(ui, v, "thickness", "轨道厚度 %", 0.8, 0.2..=5.);
                        ui.horizontal(|ui| {
                            rgb_button(ui, v, "fill", "已播放", [132, 194, 255]);
                            rgb_button(ui, v, "track", "未播放", [20, 25, 34]);
                        });
                        ui.weak(
                            "轨道紧贴画面底边，角色位于轨道上方；与该区域重叠的字幕会自动上移。",
                        );
                        Ok(())
                    })
                    .inner?;
                    Ok(())
                })
                .inner
                .unwrap_or_else(|err| self.notices.error(&format!("{err:#}")));
            ui.separator();
            ui.horizontal(|ui| {
                let w = &draft["watermark"];
                let g = &draft["progress"];
                let valid =
                    !(w["enabled"] == true && w["kind"] == "image" && st(w, "url").is_empty())
                        && !(g["enabled"] == true
                            && ((g["kind"] == "image" && st(g, "url").is_empty())
                                || (g["kind"] == "model"
                                    && video::template(&self.doc.p, st(g, "model")).is_null())));
                apply = ui.add_enabled(valid, e::Button::new("应用")).clicked();
                cancel = ui.button("取消").clicked();
            });
        });
        if apply {
            let previous = self.doc.p["meta"].clone();
            self.doc.p["meta"]["aaVideo"] = draft.clone();
            if let Err(err) = self.doc.save() {
                self.doc.p["meta"] = previous;
                self.notices
                    .error(&format!("保存视频叠加设置失败 · {err:#}"));
                self.video_overlay_draft = Some(draft);
            }
        } else if !cancel && !dialog.should_close() {
            self.video_overlay_draft = Some(draft);
        }
        true
    }
}
