use super::*;
use crate::effects::{self, BUILTINS, PLUGIN, Plugin};

fn category(p: &Plugin) -> String {
    match p.kind.as_str() {
        "transform" => "变换".into(),
        "graph" => format!("渲染图 · {} 节点", p.passes),
        "mesh" => "网格".into(),
        _ => format!("滤镜 · {} 遍", p.passes),
    }
}

pub(super) fn choose_effect(
    ui: &mut Ui,
    t: &mut V,
    objects: &[V],
    address: (&str, &str, usize),
) -> bool {
    let catalog = effects::snapshot();
    let q = &t["effectParams"];
    let kind = q["type"].as_str().unwrap_or(st(t, "effectType"));
    let current = if kind == PLUGIN {
        catalog
            .resolve(q)
            .map(|p| p.name.as_str())
            .unwrap_or(st(q, "pluginId"))
    } else {
        effects::builtin(kind).map_or(kind, |b| b.name)
    };
    let mut replacement = None;
    e::ComboBox::from_id_salt("effect-kind")
        .selected_text(format!("效果  {current}"))
        .show_ui(ui, |ui| {
            ui.weak("兼容原版 .anime");
            for b in BUILTINS {
                if ui.selectable_label(kind == b.id, b.name).clicked() && kind != b.id {
                    replacement = Some(json!({"type":b.id}));
                }
            }
            ui.separator();
            ui.weak("独立插件");
            for p in catalog.plugins.values() {
                let selected = kind == PLUGIN && q["digest"] == p.digest;
                if ui
                    .selectable_label(
                        selected,
                        format!("{} · {} v{}", p.name, category(p), p.version),
                    )
                    .on_hover_text(&p.id)
                    .clicked()
                    && !selected
                {
                    replacement = Some(p.params());
                }
            }
        });
    if let Some(next) = replacement {
        t["effectType"] = next["type"].clone();
        t["effectParams"] = next;
    }
    let q = &mut t["effectParams"];
    if q["type"] != PLUGIN {
        return false;
    }
    match catalog.resolve(q) {
        Err(e) => {
            ui.colored_label(C::YELLOW, e.to_string());
        }
        Ok(fx) => {
            ui.weak(format!("{} · v{}", fx.id, fx.version));
            if fx.api == 3 {
                super::nodes::editor(ui, q, fx, objects, address);
            }
            for field in &fx.fields {
                let mut value = field.value(&q["values"], false);
                if !field.options.is_empty() {
                    let mut index = value.round() as usize;
                    if e::ComboBox::from_id_salt(("option", field.slot))
                        .show_index(ui, &mut index, field.options.len(), |i| {
                            format!("{} · {}", field.label, field.options[i])
                        })
                        .changed()
                    {
                        if !q["values"].is_object() {
                            q["values"] = json!({});
                        }
                        q["values"][&field.key] = json!(index);
                    }
                    continue;
                }
                if ui
                    .add(e::Slider::new(&mut value, field.min..=field.max).text(&field.label))
                    .changed()
                {
                    if !q["values"].is_object() {
                        q["values"] = json!({});
                    }
                    q["values"][&field.key] = json!(value);
                }
            }
            if ui.small_button("重置插件参数").clicked() {
                q["values"] = fx.params()["values"].take();
            }
            let mut finite = q["duration"].is_number();
            if ui.checkbox(&mut finite, "限定播放时长").changed() {
                if finite {
                    q["duration"] = json!(1000)
                } else if let Some(map) = q.as_object_mut() {
                    map.remove("duration");
                }
            }
            if finite {
                inspector::num(ui, q, "duration", "时长 ms", 1000., 1., 600000., 10.);
            }
        }
    }
    true
}
pub(super) fn shortcuts(ui: &mut Ui, o: &mut V) {
    let catalog = effects::snapshot();
    let mut add = |label: &str, params: V| {
        let key = uid();
        let name = if o["animations"]
            .as_object()
            .is_some_and(|a| a.values().any(|v| v["name"] == label))
        {
            format!("{label} · {key}")
        } else {
            label.to_owned()
        };
        o["animations"][&key] = json!({"type":"track","createdAt":now(),"updatedAt":now(),"id":key,"name":name,"duration":1000,"loop":true,"tracks":[{"trackType":"effect","effectType":params["type"],"effectParams":params}]});
        push(o, "initialAnimations", json!({"name":name,"loop":true}));
    };
    for b in BUILTINS {
        if ui.button(b.name).clicked() {
            add(b.name, json!({"type":b.id,"speed":1,"amplitude":14}));
        }
    }
    for fx in catalog.plugins.values() {
        if BUILTINS
            .iter()
            .any(|b| effects::legacy(b.id).is_some_and(|p| p.digest == fx.digest))
        {
            continue;
        }
        if ui
            .push_id(&fx.digest, |ui| {
                ui.button(&fx.name)
                    .on_hover_text(format!("{} v{}", fx.id, fx.version))
                    .clicked()
            })
            .inner
        {
            add(&fx.name, fx.params());
        }
    }
}
impl Studio {
    fn refresh_effects(&mut self) {
        effects::reload();
        if let Some(view) = &mut self.view {
            view.gpu.reload_plugins();
            view.preview = None;
        }
        self.render_key.clear();
        let catalog = effects::snapshot();
        self.status = format!(
            "已加载 {} 个特效插件，{} 个错误",
            catalog.plugins.len(),
            catalog.errors.len()
        );
    }
    pub(super) fn plugin_menu(&mut self, ui: &mut Ui) -> Result<()> {
        ui.menu_button("特效插件", |ui| -> Result<()> {
            let catalog = effects::snapshot();
            ui.label(format!(
                "{} 个旧版入口 · {} 个特效插件",
                BUILTINS.len(),
                catalog.plugins.len()
            ));
            if let Some(view) = &mut self.view {
                let stats = view.preview.as_ref().map(|w| w.status());
                let (frames, count, bytes) = stats
                    .as_ref()
                    .map_or_else(|| view.gpu.feedback_stats(), |s| s.stats);
                if let Some(info) = &stats {
                    if let Some(next) = info.restored {
                        ui.weak(format!("上次磁盘恢复 · 从第 {} 帧继续", next + 1));
                    }
                    if info.busy {
                        ui.weak(&info.message);
                    }
                    if ui
                        .add_enabled(
                            view.preview.as_ref().is_some_and(|w| !w.pending),
                            e::Button::new("清空所有工程的反馈缓存"),
                        )
                        .on_hover_text("仅删除本机 AnimationAgent 反馈缓存，覆盖所有项目")
                        .clicked()
                        && let Some(w) = &mut view.preview
                    {
                        w.clear(true);
                    }
                }
                if count > 0 || frames > 0 {
                    ui.separator();
                    ui.label(format!(
                        "反馈缓存 · {count} 份 · {:.1} MiB",
                        bytes as f64 / 1048576.
                    ))
                    .on_hover_text(
                        "按 RGBA8 像素估算，最多 128 份或 128 MiB。不含当前画面和其他渲染资源。",
                    );
                    ui.label(format!("上次反馈定位渲染 {frames} 帧"));
                    if ui
                        .add_enabled(
                            count > 0 && view.preview.as_ref().is_none_or(|w| !w.pending),
                            e::Button::new("清空内存检查点"),
                        )
                        .on_hover_text("保留磁盘缓存和当前播放画面")
                        .clicked()
                    {
                        if let Some(w) = &mut view.preview {
                            w.clear(false);
                        } else {
                            view.gpu.drop_checkpoints();
                        }
                    }
                    ui.separator();
                }
            }
            if ui.button("安装插件目录…").clicked()
                && let Some(dir) = rfd::FileDialog::new().pick_folder()
            {
                let pixel = Plugin::read(&dir)?;
                if super::sharing::confirm(
                    "安装特效插件",
                    format!(
                        "{} · {} v{}\n{}\n仅安装可信来源。",
                        pixel.name,
                        pixel.id,
                        pixel.version,
                        dir.display()
                    ),
                ) {
                    effects::install(&pixel)?;
                    self.refresh_effects();
                }
                ui.close();
            }
            if ui.button("重新扫描并刷新预览").clicked() {
                self.refresh_effects();
                ui.close();
            }
            if let Ok(path) = effects::user_dir() {
                ui.label(path.display().to_string());
                #[cfg(windows)]
                if ui.button("打开用户插件目录").clicked() {
                    std::fs::create_dir_all(&path)?;
                    std::process::Command::new("explorer.exe")
                        .arg(&path)
                        .spawn()?;
                    ui.close();
                }
            }
            ui.separator();
            e::ScrollArea::vertical()
                .max_height(300.)
                .show(ui, |ui| -> Result<()> {
                    for (label, path, enabled) in &catalog.users {
                        let mut value = *enabled;
                        if ui
                            .push_id(path, |ui| ui.checkbox(&mut value, label).changed())
                            .inner
                        {
                            let marker = path.join("disabled");
                            if value {
                                std::fs::remove_file(marker)?;
                            } else {
                                std::fs::File::create_new(marker)?;
                            }
                            self.refresh_effects();
                            ui.close();
                        }
                    }
                    ui.weak("当前可用");
                    for p in catalog.plugins.values() {
                        ui.label(format!(
                            "{} · {} · {} v{}",
                            p.name,
                            category(p),
                            p.id,
                            p.version
                        ))
                        .on_hover_text(&p.digest);
                    }
                    for err in &catalog.errors {
                        ui.colored_label(C::YELLOW, err);
                    }
                    Ok(())
                })
                .inner?;
            if ui.button("核对工程依赖").clicked() {
                let mut deps = BTreeSet::new();
                effects::visit(&self.doc.p, &mut |q| {
                    deps.insert(match catalog.resolve(q) {
                        Ok(p) => format!("已安装 {} v{}", p.id, p.version),
                        Err(e) => e.to_string(),
                    });
                    Ok(())
                })?;
                rfd::MessageDialog::new()
                    .set_title("工程特效依赖")
                    .set_description(if deps.is_empty() {
                        "没有启用的特效插件".into()
                    } else {
                        deps.into_iter().collect::<Vec<_>>().join("\n")
                    })
                    .show();
                ui.close();
            }
            Ok(())
        })
        .inner
        .transpose()?;
        Ok(())
    }
}
