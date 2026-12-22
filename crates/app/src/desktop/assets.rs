use super::*;

pub(super) mod batch;
mod inventory;
mod pictures;
pub(super) mod personal;
mod relink;
mod templates;
mod video;
#[cfg(test)]
mod tests;

pub(crate) fn insert_video_scene(
    d: &mut Document,
    asset: &V,
    clip: &crate::timeline::VideoClip,
) -> anyhow::Result<()> {
    video::insert_scene(d, asset, clip)
}

const FIELDS: [(&str, &str, &str); 7] = [
    ("props", "道具", "prop"),
    ("backgrounds", "背景", "background"),
    ("expressions", "表情", "expression"),
    ("sounds", "音效", "audio"),
    ("musics", "配乐", "audio"),
    ("compositeCharacters", "人物模型", "character"),
    ("sceneTemplates", "场景模板", "template"),
];

fn entries<'a>(p: &'a V, field: &str) -> Vec<&'a V> {
    match field {
        "expressions" => p[field]
            .as_object()
            .into_iter()
            .flat_map(|m| m.values())
            .collect(),
        "compositeCharacters" | "sceneTemplates" => arr(p, field).iter().collect(),
        _ => arr(&p["assets"], field).iter().collect(),
    }
}

fn entry_mut<'a>(p: &'a mut V, field: &str, key: &str) -> Option<&'a mut V> {
    match field {
        "expressions" => p.get_mut(field)?.get_mut(key),
        "compositeCharacters" | "sceneTemplates" => p
            .get_mut(field)?
            .as_array_mut()?
            .iter_mut()
            .find(|v| v["id"] == key),
        _ => p
            .get_mut("assets")?
            .get_mut(field)?
            .as_array_mut()?
            .iter_mut()
            .find(|v| v["id"] == key),
    }
}

fn parse_tags<'a>(tags: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    tags.into_iter()
        .flat_map(|s| s.split([',', '，', '\n', '、']))
        .map(str::trim)
        .filter(|s| !s.is_empty() && seen.insert(s.to_lowercase()))
        .map(str::to_owned)
        .collect()
}

fn tag_ui(ui: &mut Ui, item: &mut V, recommended: &[String]) {
    let id = ui.make_persistent_id("asset-tag-input");
    let mut input = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_default();
    let mut tags = parse_tags(arr(item, "tags").iter().filter_map(V::as_str));
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        tags.retain(|tag| {
            let keep = !ui
                .small_button(format!("{tag} ×"))
                .on_hover_text("删除标签")
                .clicked();
            changed |= !keep;
            keep
        });
    });
    ui.horizontal_wrapped(|ui| {
        let response = ui.add(
            egui::TextEdit::singleline(&mut input)
                .desired_width(105.)
                .hint_text("添加标签"),
        );
        if ui.small_button("添加").clicked()
            || response.lost_focus() && ui.input(|i| i.key_pressed(e::Key::Enter))
        {
            tags = parse_tags(tags.iter().map(String::as_str).chain([input.as_str()]));
            input.clear();
            changed = true;
        }
        ui.menu_button("已有标签", |ui| {
            if recommended.is_empty() {
                ui.weak("暂无标签");
            }
            e::ScrollArea::vertical().max_height(180.).show(ui, |ui| {
                for tag in recommended {
                    if ui.button(tag).clicked() {
                        tags = parse_tags(tags.iter().map(String::as_str).chain([tag.as_str()]));
                        changed = true;
                        ui.close();
                    }
                }
            });
        });
    });
    if changed {
        item["tags"] = json!(tags);
    }
    ui.data_mut(|d| d.insert_temp(id, input));
}

const GENDERS: &[(&str, &str)] = &[("male", "男"), ("female", "女"), ("other", "其他")];

#[derive(Clone, Default)]
struct Filters {
    format: usize,
    gender: usize,
    oldest: bool,
}

fn visible(item: &V, query: &str, filter: &Filters, image: bool) -> bool {
    let dynamic = item["type"] == "video"
        || !arr(item, "frames").is_empty()
        || !arr(item, "speakingFrames").is_empty();
    (!image || filter.format == 0 || (filter.format == 2) == dynamic)
        && (filter.gender == 0 || {
            let gender = st(item, "gender");
            let key = GENDERS[filter.gender - 1].0;
            gender == key || gender.is_empty() && key == "other"
        })
        && (st(item, "name").to_lowercase().contains(query)
            || arr(item, "tags")
                .iter()
                .filter_map(V::as_str)
                .any(|s| s.to_lowercase().contains(query)))
}

fn sort_items(items: &mut [&V], oldest: bool) {
    items.sort_by(|a, b| {
        let time = |x: &V| x["createdAt"].as_u64().unwrap_or(0);
        let order = time(a).cmp(&time(b));
        (if oldest { order } else { order.reverse() }).then_with(|| st(a, "id").cmp(st(b, "id")))
    });
}

fn invert(selected: &mut BTreeSet<String>, ids: &[String]) {
    for id in ids {
        if !selected.remove(id) {
            selected.insert(id.clone());
        }
    }
}

fn delete_items(p: &mut V, field: &str, selected: &BTreeSet<String>) -> (usize, Vec<String>) {
    let mut removed = 0;
    let mut failed = vec![];
    for id in selected {
        let Some(item) = entries(p, field).into_iter().find(|v| v["id"] == *id) else {
            continue;
        };
        let name = st(item, "name").to_owned();
        match crate::library::remove(p, field, id) {
            Ok(()) => removed += 1,
            Err(e) => failed.push(format!("{name}：{e}")),
        }
    }
    (removed, failed)
}

impl Studio {
    pub(super) fn assets(&mut self, ui: &mut Ui) -> Result<()> {
        if self.personal_controls(ui)? {return Ok(())}
        let path = self.doc.asset_path();
        let scope = e::Id::unique(("asset-manager", &path));
        ui.menu_button("＋ 导入 ▾", |ui| -> Result<()> {
            self.import_controls(ui, true)?;
            ui.separator();
            batch::controls(ui, scope, self.source, &mut self.status);
            Ok(())
        })
        .inner
        .transpose()?;
        inventory::controls(ui, scope, &mut self.doc, &mut self.status);
        relink::controls(ui, scope, &mut self.doc, &mut self.status);
        ui.horizontal_wrapped(|ui| {
            for (i, k) in ["道具", "背景", "表情"].iter().enumerate() {
                ui.selectable_value(&mut self.source, i, *k);
            }
        });

        ui.weak("也可把文件拖入窗口");
        ui.add(e::TextEdit::singleline(&mut self.filter).hint_text("搜索名称或标签"));
        let query = self.filter.trim().to_lowercase();
        let recommended = parse_tags(
            FIELDS
                .iter()
                .flat_map(|(field, _, _)| entries(&self.doc.p, field))
                .flat_map(|v| arr(v, "tags").iter().filter_map(V::as_str)),
        );
        ui.separator();
        ui.push_id(scope, |ui| -> Result<()> {
            for (field, label, kind) in FIELDS {
                let count = entries(&self.doc.p, field).len();
                e::CollapsingHeader::new(format!("{label}  {count}"))
                    .id_salt(field)
                    .default_open(count > 0 && field == FIELDS[self.source.min(2)].0)
                    .show(ui, |ui| {
                        self.asset_section(ui, field, kind, &query, &recommended)
                    })
                    .body_returned
                    .transpose()?;
            }
            pictures::symbols(ui, &mut self.doc, &mut self.status)?;
            templates::controls(ui, scope, self, &recommended);
            Ok(())
        })
        .inner?;
        if ui.button("选中图层存为模型").clicked() {
            match crate::library::character_template(self.doc.scene(), &self.doc.object) {
                Ok(model) => push(&mut self.doc.p, "compositeCharacters", model),
                Err(e) => self.status = e.to_string(),
            }
        }
        batch::poll_audio(ui, &path, &mut self.status);
        self.asset_bgm(ui)
    }

    fn asset_section(
        &mut self,
        ui: &mut Ui,
        field: &str,
        kind: &str,
        query: &str,
        recommended: &[String],
    ) -> Result<()> {
        let scope = ui.make_persistent_id(field);
        let image = matches!(kind, "prop" | "background" | "expression");
        let gender = matches!(kind, "expression" | "character" | "template");
        let mut filter = ui
            .data(|d| d.get_temp::<Filters>(scope.with("filter")))
            .unwrap_or_default();
        ui.horizontal_wrapped(|ui| {
            if image {
                for (i, label) in ["全部", "静态", "动态"].into_iter().enumerate() {
                    ui.selectable_value(&mut filter.format, i, label);
                }
            }
            if gender {
                let labels = ["全部性别", "男", "女", "其他"];
                e::ComboBox::from_id_salt(scope.with("gender"))
                    .selected_text(labels[filter.gender])
                    .show_ui(ui, |ui| {
                        for (i, label) in labels.into_iter().enumerate() {
                            ui.selectable_value(&mut filter.gender, i, label);
                        }
                    });
            }
            ui.toggle_value(&mut filter.oldest, "最旧优先");
        });
        ui.data_mut(|d| d.insert_temp(scope.with("filter"), filter.clone()));
        let mut items = entries(&self.doc.p, field);
        let mut selected = ui
            .data(|d| d.get_temp::<BTreeSet<String>>(scope.with("selected")))
            .unwrap_or_default();
        selected.retain(|id| items.iter().any(|a| a["id"] == *id));
        items.retain(|v| visible(v, query, &filter, image));
        sort_items(&mut items, filter.oldest);
        let ids = items
            .iter()
            .map(|v| st(v, "id").to_owned())
            .collect::<Vec<_>>();
        let delete = ui
            .horizontal_wrapped(|ui| {
                if ui.small_button("全选可见").clicked() {
                    selected.extend(ids.iter().cloned());
                }
                if ui.small_button("反选可见").clicked() {
                    invert(&mut selected, &ids);
                }
                if ui.small_button("清空选择").clicked() {
                    selected.clear();
                }
                ui.add_enabled(
                    !selected.is_empty(),
                    e::Button::new(format!("移除选中 ({})", selected.len())),
                )
                .clicked()
            })
            .inner;
        if delete && confirm_remove(selected.len()) {
            let (removed, failed) = delete_items(&mut self.doc.p, field, &selected);
            selected.retain(|id| entries(&self.doc.p, field).iter().any(|a| a["id"] == *id));
            ui.data_mut(|d| {
                d.insert_temp(
                    scope.with("result"),
                    format!(
                        "已移除 {removed} 项，失败 {} 项。{}",
                        failed.len(),
                        failed.join("；")
                    ),
                )
            });
        }
        if let Some(result) = ui.data(|d| d.get_temp::<String>(scope.with("result"))) {
            ui.label(result);
        }
        let mut grid = ui
            .data(|d| d.get_temp::<bool>(scope.with("grid")))
            .unwrap_or(true);
        if image || kind == "template" {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut grid, true, "缩略图");
                ui.selectable_value(&mut grid, false, "详细列表");
            });
            ui.data_mut(|d| d.insert_temp(scope.with("grid"), grid));
            if grid {
                let cols = ((ui.available_width() + ui.spacing().item_spacing.x)
                    / (88. + ui.spacing().item_spacing.x))
                    .floor()
                    .max(1.) as usize;
                for row in ids.chunks(cols) {
                    ui.horizontal_top(|ui| {
                        for key in row {
                            let Some(item) =
                                entry_mut(&mut self.doc.p, field, key).map(|v| v.clone())
                            else {
                                continue;
                            };
                            ui.push_id(key, |ui| {
                                ui.allocate_ui_with_layout(
                                    e::vec2(88., 104.),
                                    e::Layout::top_down(e::Align::Center),
                                    |ui| {
                                        pictures::thumbnail(
                                            ui,
                                            self.doc.root(),
                                            pictures::cover(&item, kind == "expression"),
                                            72.,
                                        );
                                        let name = st(&item, "name");
                                        if ui
                                            .add(e::Button::new(name).truncate())
                                            .on_hover_text(format!("{} · 点击预览或插入", name))
                                            .clicked()
                                        {
                                            if kind == "template" {
                                                templates::open_preview(ui, self, &item);
                                            } else {
                                                self.insert_asset(kind, &item);
                                            }
                                        }
                                        video::menu(ui, self, &item);
                                        if ui.small_button("收进库").on_hover_text("预览依赖并收进我的素材库").clicked() {
                                            self.collect_personal(field, key);
                                        }
                                        let mut mark = selected.contains(key);
                                        if ui.checkbox(&mut mark, "选择").changed() {
                                            if mark {
                                                selected.insert(key.clone());
                                            } else {
                                                selected.remove(key);
                                            }
                                        }
                                    },
                                );
                            });
                        }
                    });
                }
                ui.data_mut(|d| d.insert_temp(scope.with("selected"), selected));
                return Ok(());
            }
        }
        for key in ids {
            let Some(item) = entry_mut(&mut self.doc.p, field, &key).map(|v| v.clone()) else {
                continue;
            };
            let mut marked = selected.contains(&key);
            ui.push_id((field, &key), |ui| -> Result<()> {
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut marked, "");
                    if image || kind == "template" { pictures::thumbnail(ui, self.doc.root(), pictures::cover(&item, kind == "expression"), 44.); }
                    let label = if kind == "template" { format!("预览 {}", st(&item, "name")) } else { format!("＋ {}", st(&item, "name")) };
                    if field == "musics" { ui.label(st(&item, "name")); } else if ui.button(label).clicked() {
                        if kind == "template" {
                            templates::open_preview(ui, self, &item);
                        } else { self.insert_asset(kind, &item); }
                    }
                    video::menu(ui, self, &item);
                    if ui.small_button("收进库").clicked() {self.collect_personal(field, &key);}
                    if kind == "character" && ui.small_button("建人物").clicked() {
                        crate::library::add_actor(&mut self.doc.p, &item);
                        self.workspace.request(PanelId::Actors);
                    }
                    if kind == "audio" && ui.small_button("设为配乐").clicked() {
                        let ep = &mut self.doc.p["episodes"][self.doc.ep];
                        if let (Some(first), Some(last)) = (arr(ep, "scenes").first(), arr(ep, "scenes").last()) {
                            let track = json!({"id":uid(),"assetId":item["id"],"start":{"sceneId":first["id"],"blockId":null},"end":{"sceneId":last["id"],"blockId":null},"volume":0.5,"loop":true});
                            push(ep, "bgmTracks", track);
                        }
                    }
                    if ui.small_button("移除").clicked() {
                        self.status = match crate::library::remove(&mut self.doc.p, field, &key) {
                            Ok(()) => "已移除素材，保留磁盘文件".into(), Err(e) => e.to_string(),
                        };
                    }
                });
                let project = self.doc.asset_path();
                let root = self.doc.root().to_owned();
                if let Some(item) = entry_mut(&mut self.doc.p, field, &key) {
                    ui.collapsing("编辑素材", |ui| -> Result<()> {
                        inspector::text(ui, item, "name", "名称", false);
                        tag_ui(ui, item, recommended);
                        if gender { inspector::choice(ui, item, "gender", "性别", GENDERS); }
                        if image { pictures::editor(ui, &project, &root, item, kind == "expression")?; }
                        if kind == "audio" { batch::audio_editor(ui, &project, &root, item); }
                        if kind == "template" { templates::editor(ui, &project, &root, item)?; }
                        Ok(())
                    }).body_returned.transpose()?;
                }
                Ok(())
            }).inner?;
            if marked && entry_mut(&mut self.doc.p, field, &key).is_some() {
                selected.insert(key);
            } else {
                selected.remove(&key);
            }
        }
        ui.data_mut(|d| d.insert_temp(scope.with("selected"), selected));
        Ok(())
    }

    fn insert_asset(&mut self, kind: &str, item: &V) {
        if kind == "character" || kind == "template" {
            self.doc.instantiate(item);
        } else {
            let mut o = self.doc.make(kind, st(item, "name"));
            o["refId"] = item["id"].clone();
            if kind == "background" {
                o["width"] = json!(1456);
                o["height"] = json!(819);
            }
            crate::project::imports::fit(&mut o, item);
            if item["type"] == "video" {
                crate::timeline::VideoClip::read(&o, item).write(&mut o);
            }
            self.doc.insert(o);
        }
        self.setup = true;
        self.workspace.request(PanelId::Properties);
    }

    fn asset_bgm(&mut self, ui: &mut Ui) -> Result<()> {
        let assets = &self.doc.p["assets"];
        let sounds = arr(assets, "sounds")
            .iter()
            .chain(arr(assets, "musics"))
            .map(|v| (st(v, "id").to_string(), st(v, "name").to_string()))
            .collect::<Vec<_>>();
        let ep = &mut self.doc.p["episodes"][self.doc.ep];
        let bounds = arr(ep, "scenes")
            .iter()
            .map(|s| {
                (
                    st(s, "id").to_owned(),
                    st(s, "title").to_owned(),
                    arr(s, "script")
                        .iter()
                        .enumerate()
                        .map(|(i, b)| {
                            (
                                st(b, "id").to_owned(),
                                format!(
                                    "{} {}",
                                    i + 1,
                                    st(b, "text").chars().take(10).collect::<String>()
                                ),
                            )
                        })
                        .collect::<Vec<_>>(),
                )
            })
            .collect::<Vec<_>>();
        ui.separator();
        inspector::check(ui, ep, "aaAutoDuck", "说话时自动压低配乐", false);
        if ep["aaAutoDuck"] == true {
            ui.push_id("episode_duck", |ui| duck_controls(ui, ep));
        }
        ui.weak("按实际配音触发，停顿后恢复。每条配乐可独立设置，不影响音效和视频原声。");
        let default_profile = media::DuckProfile::read(ep);
        let enabled = ep["aaAutoDuck"] == true;
        if let Some(tracks) = ep.get_mut("bgmTracks").and_then(V::as_array_mut) {
            let mut remove = None;
            for (i, t) in tracks.iter_mut().enumerate() {
                ui.push_id(i, |ui| {
                    let name = sounds.iter().find(|(id, _)| t["assetId"] == *id)
                        .map_or("未选择", |(_, name)| name.as_str());
                    let mode = match t["aaAutoDuck"].as_bool() {
                        Some(true) => "独立闪避",
                        Some(false) => "不闪避",
                        None if enabled => "跟随闪避",
                        None => "跟随分集",
                    };
                    e::CollapsingHeader::new(format!("配乐 {} · {name} · {mode}", i + 1))
                        .id_salt("bgm_track").show(ui, |ui| {
                        let pairs = sounds
                            .iter()
                            .map(|(a, b)| (a.as_str(), b.as_str()))
                            .collect::<Vec<_>>();
                        inspector::choice(ui, t, "assetId", "音频", &pairs);
                        inspector::num(ui, t, "volume", "音量", 1., 0., 1., 0.01);
                        inspector::check(ui, t, "loop", "循环", false);
                        track_duck(ui, t, default_profile, enabled);
                        for (key, label) in [("fadeIn", "淡入 秒"), ("fadeOut", "淡出 秒")] {
                            inspector::num(ui, t, key, label, 0., 0., 300., 0.1);
                        }
                        for (key, label) in [("start", "开始"), ("end", "结束")] {
                            ui.push_id(key, |ui| {
                                let m = &mut t[key];
                                let before = m["sceneId"].clone();
                                let scenes = bounds
                                    .iter()
                                    .map(|(id, title, _)| (id.as_str(), title.as_str()))
                                    .collect::<Vec<_>>();
                                inspector::choice(ui, m, "sceneId", label, &scenes);
                                if before != m["sceneId"] {
                                    m["blockId"] = V::Null;
                                }
                                if let Some((_, _, blocks)) =
                                    bounds.iter().find(|(id, _, _)| m["sceneId"] == *id)
                                {
                                    let opts = blocks
                                        .iter()
                                        .map(|(id, text)| (id.as_str(), text.as_str()))
                                        .collect::<Vec<_>>();
                                    inspector::choice(ui, m, "blockId", "剧本段", &opts);
                                    if ui.small_button(format!("使用场景{label}")).clicked() {
                                        m["blockId"] = V::Null;
                                    }
                                }
                            });
                        }
                        if ui.button("移除配乐").clicked() {
                            remove = Some(i);
                        }
                    });
                });
            }
            if let Some(i) = remove {
                tracks.remove(i);
            }
        }
        Ok(())
    }
}

fn duck_controls(ui: &mut Ui, target: &mut V) {
    let mut profile = media::DuckProfile::read(target);
    let before = profile;
    ui.horizontal_wrapped(|ui| {
        ui.label("闪避预设");
        for (name, preset) in media::DuckProfile::PRESETS {
            ui.selectable_value(&mut profile, preset, name);
        }
    });
    let mut percent = profile.keep * 100.;
    if ui
        .add(
            e::Slider::new(&mut percent, 0.0..=100.)
                .text("配乐保留")
                .suffix("%"),
        )
        .changed()
    {
        profile.keep = percent / 100.;
    }
    ui.add(
        e::Slider::new(&mut profile.attack_ms, 0.0..=500.)
            .text("提前压低")
            .suffix(" ms"),
    );
    ui.add(
        e::Slider::new(&mut profile.release_ms, 0.0..=2000.)
            .text("恢复用时")
            .suffix(" ms"),
    );
    if profile != before {
        profile.write(target);
    }
}

fn track_duck(ui: &mut Ui, track: &mut V, default: media::DuckProfile, enabled: bool) {
    let before = track["aaAutoDuck"].as_bool();
    let mut mode = before;
    ui.horizontal_wrapped(|ui| {
        ui.label("闪避");
        ui.selectable_value(&mut mode, None, "跟随分集");
        ui.selectable_value(&mut mode, Some(true), "独立");
        ui.selectable_value(&mut mode, Some(false), "关闭");
    });
    if mode != before {
        set_track_duck(track, mode, default);
    }
    match mode {
        Some(true) => duck_controls(ui, track),
        None if enabled => {
            ui.weak(format!(
                "分集：保留 {:.0}% · 提前 {} ms · 恢复 {} ms",
                default.keep * 100.,
                default.attack_ms,
                default.release_ms
            ));
        }
        None => {
            ui.weak("分集闪避已关闭");
        }
        Some(false) => {}
    }
}

fn set_track_duck(track: &mut V, mode: Option<bool>, default: media::DuckProfile) {
    match mode {
        // Keep the last independent settings when temporarily bypassed.
        Some(true) if track["aaDuckGain"].is_null() => default.write(track),
        Some(active) => track["aaAutoDuck"] = json!(active),
        None => {
            if let Some(fields) = track.as_object_mut() {
                fields.remove("aaAutoDuck");
            }
        }
    }
}

#[test]
fn duck_mode_switch_restores_independent_settings() {
    let mut track = json!({"volume":0.5});
    let first = media::DuckProfile::PRESETS[0].1;
    let other = media::DuckProfile::PRESETS[2].1;
    set_track_duck(&mut track, Some(true), first);
    assert_eq!(media::DuckProfile::read(&track), first);
    other.write(&mut track);
    set_track_duck(&mut track, Some(false), first);
    assert_eq!(track["aaAutoDuck"], false);
    set_track_duck(&mut track, None, first);
    assert!(track.get("aaAutoDuck").is_none());
    set_track_duck(&mut track, Some(true), first);
    assert_eq!(track["aaAutoDuck"], true);
    assert_eq!(media::DuckProfile::read(&track), other);
    assert_eq!(track["volume"], json!(0.5));
}

fn confirm_remove(count: usize) -> bool {
    crate::dialog::confirm("移除素材", format!("移除 {count} 项？磁盘文件不会删除。"))
}
