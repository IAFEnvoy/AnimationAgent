use super::*;
use std::io::Cursor;

fn is_below<'a>(objects: &'a [V], mut obj: &'a V, parent: &str) -> bool {
    for _ in 0..objects.len() {
        let id = st(obj, "parentId");
        if id == parent {
            return true;
        }
        let Some(next) = objects.iter().find(|v| !id.is_empty() && v["id"] == id) else {
            return false;
        };
        obj = next;
    }
    false
}

pub(super) fn toggle(objects: &[V], chosen: &mut BTreeSet<String>, id: &str, on: bool) {
    for object in objects
        .iter()
        .filter(|v| v["id"] == id || is_below(objects, v, id))
    {
        let key = st(object, "id");
        if on {
            chosen.insert(key.to_owned());
        } else {
            chosen.remove(key);
        }
    }
    if !on {
        return;
    }
    let mut key = id;
    for _ in 0..objects.len() {
        let Some(obj) = objects.iter().find(|o| o["id"] == key) else {
            break;
        };
        key = st(obj, "parentId");
        if key.is_empty() || !chosen.insert(key.to_owned()) {
            break;
        }
    }
}

fn clean_dependencies(value: &mut V, chosen: &BTreeSet<String>) {
    match value {
        V::Array(items) => items
            .iter_mut()
            .for_each(|item| clean_dependencies(item, chosen)),
        V::Object(map) => {
            for key in ["parentId", "targetObjectId", "targetId"] {
                if map
                    .get(key)
                    .and_then(V::as_str)
                    .is_some_and(|k| !chosen.contains(k))
                {
                    map.remove(key);
                }
            }
            for key in [
                "childIds",
                "renderChain",
                "targetIds",
                "objectIds",
                "memberIds",
            ] {
                if let Some(ids) = map.get_mut(key).and_then(V::as_array_mut) {
                    ids.retain(|id| id.as_str().is_some_and(|id| chosen.contains(id)));
                }
            }
            if map.get("type").and_then(V::as_str) == Some(crate::effects::PLUGIN) {
                if let Some(nodes) = map.get_mut("nodes") {
                    crate::effects::links::visit(nodes, |row| {
                        for i in 0..arr(row, "inputs").len() {
                            let outside = row["inputs"][i]
                                .as_str()
                                .and_then(|s| s.split_once(':'))
                                .is_some_and(|(prefix, id)| {
                                    matches!(prefix, "@object" | "@post") && !chosen.contains(id)
                                });
                            if outside {
                                row["inputs"][i] = json!("source");
                                if let Some(bindings) =
                                    row.get_mut("bindings").and_then(V::as_object_mut)
                                {
                                    bindings.remove(&i.to_string());
                                }
                            }
                        }
                    });
                }
                return;
            }
            map.values_mut().for_each(|v| clean_dependencies(v, chosen));
        }
        _ => {}
    }
}

pub(super) fn subset(setup: &V, chosen: &BTreeSet<String>) -> V {
    let src = arr(setup, "objects");
    let keep = src
        .iter()
        .filter(|v| chosen.contains(st(v, "id")))
        .map(|v| st(v, "id").to_owned())
        .collect::<BTreeSet<_>>();
    let mut objects = src
        .iter()
        .filter(|v| keep.contains(st(v, "id")))
        .cloned()
        .collect::<Vec<_>>();
    for object in &mut objects {
        let parent = st(object, "parentId").to_owned();
        clean_dependencies(object, &keep);
        // A defensive fallback for old/external templates with a missing parent.
        if !parent.is_empty()
            && !keep.contains(&parent)
            && let Some(i) = src.iter().position(|o| o["id"] == object["id"])
        {
            world_transform(src, i).apply_to(object);
        }
    }
    let roots = objects
        .iter()
        .filter(|v| st(v, "parentId").is_empty())
        .map(|v| st(v, "id"))
        .collect::<BTreeSet<_>>();
    let mut chain = arr(setup, "renderChain")
        .iter()
        .filter_map(V::as_str)
        .filter(|id| roots.contains(id))
        .collect::<Vec<_>>();
    for v in &objects {
        let id = st(v, "id");
        if roots.contains(id) && !chain.contains(&id) {
            chain.push(id);
        }
    }
    let mut camera = setup["camera"].clone();
    if !camera.is_null() {
        clean_dependencies(&mut camera, &keep);
    }
    json!({"objects":objects,"renderChain":chain,"camera":camera})
}

#[derive(Clone)]
struct Save {
    setup: V,
    meta: V,
    chosen: BTreeSet<String>,
}

#[derive(Clone)]
struct Preview {
    item: V,
    texture: Option<e::TextureHandle>,
    error: Option<String>,
}

fn preview_id(d: &Document) -> e::Id {
    e::Id::unique(("template-preview", &d.path))
}

fn render(studio: &Studio, template: &V) -> Result<image::RgbaImage> {
    let size = &studio.doc.p["meta"]["resolution"];
    let w = n(size, "w", 1920.).max(1.);
    let h = n(size, "h", 1080.).max(1.);
    let scale = 384. / w.max(h);
    let (w, h) = (
        (w * scale).round().max(1.) as u32,
        (h * scale).round().max(1.) as u32,
    );
    let mut renderer = if let Some(view) = &studio.view {
        Renderer::new(view.owner.device.clone(), view.owner.queue.clone(), w, h)
    } else {
        Renderer::headless(w, h)?
    };
    let mut setup = json!({"objects":template["objects"],"renderChain":template["renderChain"]});
    setup["camera"] = if template["camera"].is_object() {
        template["camera"].clone()
    } else {
        studio.doc.scene()["setup"]["camera"].clone()
    };
    renderer.draw_scene(
        studio.doc.root(),
        &studio.doc.p,
        &json!({"setup":setup,"script":[]}),
        0.,
        true,
    );
    ensure!(renderer.warning.is_empty(), "{}", renderer.warning);
    image::RgbaImage::from_raw(w, h, renderer.pixels()?).context("模板预览尺寸无效")
}

pub(super) fn open_preview(ui: &Ui, studio: &Studio, item: &V) {
    let mut preview = Preview {
        item: item.clone(),
        texture: None,
        error: None,
    };
    match render(studio, item) {
        Ok(img) => {
            preview.texture = Some(ui.ctx().load_texture(
                "template-preview",
                e::ColorImage::from_rgba_unmultiplied(
                    [img.width() as usize, img.height() as usize],
                    img.as_raw(),
                ),
                e::TextureOptions::LINEAR,
            ))
        }
        Err(e) => preview.error = Some(format!("无法渲染预览：{e}")),
    }
    ui.data_mut(|d| d.insert_temp(preview_id(&studio.doc), preview));
}

fn save_thumbnail(studio: &Studio, item: &V) -> Result<String> {
    let img = render(studio, item)?;
    let mut bytes = Cursor::new(Vec::new());
    img.write_to(&mut bytes, image::ImageFormat::Png)?;
    crate::media::write_asset(&studio.doc.asset_path(), &bytes.into_inner(), "png")
}

pub(super) fn controls(ui: &mut Ui, scope: e::Id, studio: &mut Studio, recommended: &[String]) {
    let key = scope.with("save-subset");
    if ui.button("选择图层存为场景模板").clicked() {
        let setup = studio.doc.scene()["setup"].clone();
        let chosen = arr(&setup, "objects")
            .iter()
            .map(|v| st(v, "id").to_owned())
            .collect();
        let meta = json!({"name":studio.doc.scene()["title"],"tags":[],"gender":"other"});
        ui.data_mut(|d| {
            d.insert_temp(
                key,
                Save {
                    setup,
                    meta,
                    chosen,
                },
            )
        });
    }
    if let Some(mut draft) = ui.data(|d| d.get_temp::<Save>(key)) {
        let mut save = false;
        let mut cancel = false;
        let modal = e::Modal::new(key).show(ui.ctx(), |ui| {
            ui.heading("保存场景模板");
            ui.weak("勾选组会纳入其子图层；勾选单个子图层会同时保留父组。不会复制剧本或未选对象。");
            inspector::text(ui, &mut draft.meta, "name", "名称", false);
            tag_ui(ui, &mut draft.meta, recommended);
            let objects = arr(&draft.setup, "objects");
            ui.horizontal(|ui| {
                if ui.small_button("全选").clicked() {
                    draft.chosen = objects.iter().map(|v| st(v, "id").to_owned()).collect();
                }
                if ui.small_button("清空").clicked() {
                    draft.chosen.clear();
                }
            });
            e::ScrollArea::vertical().max_height(300.).show(ui, |ui| {
                for obj in objects {
                    let id = st(obj, "id");
                    let parent = st(obj, "parentId");
                    let parent = objects.iter().find(|o| o["id"] == parent);
                    let mut checked = draft.chosen.contains(id);
                    let label = parent.map_or_else(
                        || st(obj, "name").to_owned(),
                        |p| format!("{} › {}", st(p, "name"), st(obj, "name")),
                    );
                    if ui
                        .push_id(id, |ui| ui.checkbox(&mut checked, label))
                        .inner
                        .changed()
                    {
                        toggle(objects, &mut draft.chosen, id, checked);
                    }
                }
            });
            ui.horizontal(|ui| {
                save = ui
                    .add_enabled(
                        !draft.chosen.is_empty() && !st(&draft.meta, "name").trim().is_empty(),
                        e::Button::new("保存模板"),
                    )
                    .clicked();
                cancel = ui.button("取消").clicked();
            });
        });
        if save {
            let mut item = subset(&draft.setup, &draft.chosen);
            item["id"] = json!(uid());
            item["createdAt"] = json!(now());
            for field in ["name", "gender", "tags"] {
                item[field] = draft.meta[field].clone();
            }
            studio.status = match save_thumbnail(studio, &item) {
                Ok(url) => {
                    item["url"] = json!(url);
                    "已保存场景模板".into()
                }
                Err(e) => format!("已保存模板，未生成缩略图：{e}"),
            };
            push(&mut studio.doc.p, "sceneTemplates", item);
        }
        ui.data_mut(|d| {
            if cancel || save || modal.should_close() {
                d.remove::<Save>(key);
            } else {
                d.insert_temp(key, draft);
            }
        });
    }
    let id = preview_id(&studio.doc);
    if let Some(preview) = ui.data(|d| d.get_temp::<Preview>(id)) {
        let mut insert = false;
        let mut cancel = false;
        let modal = e::Modal::new(id).show(ui.ctx(), |ui| {
            ui.heading(format!("模板预览：{}", st(&preview.item, "name")));
            if let Some(texture) = &preview.texture {
                ui.image((texture.id(), texture.resolution_vec2()));
            } else {
                pictures::thumbnail(
                    ui,
                    studio.doc.root(),
                    pictures::cover(&preview.item, false),
                    192.,
                );
                if let Some(error) = &preview.error {
                    ui.label(error);
                }
            }
            ui.weak("只预览布置；确认后以新的图层 ID 插入当前场景。");
            e::ScrollArea::vertical().max_height(130.).show(ui, |ui| {
                for object in arr(&preview.item, "objects") {
                    ui.label(format!("{} · {}", st(object, "name"), st(object, "type")));
                }
            });
            ui.horizontal(|ui| {
                insert = ui
                    .add_enabled(
                        !arr(&preview.item, "objects").is_empty(),
                        e::Button::new("插入场景"),
                    )
                    .clicked();
                cancel = ui.button("取消").clicked();
            });
        });
        if insert {
            studio.insert_asset("template", &preview.item);
        }
        if insert || cancel || modal.should_close() {
            ui.data_mut(|d| d.remove::<Preview>(id));
        }
    }
}

pub(super) fn editor(ui: &mut Ui, project: &Path, root: &Path, item: &mut V) -> Result<()> {
    inspector::text(ui, item, "description", "备注", true);
    ui.horizontal(|ui| pictures::thumbnail(ui, root, pictures::cover(item, false), 100.));
    if ui.small_button("替换模板缩略图").clicked()
        && let Some(path) = pictures::pick_image()
    {
        let (url, _) = pictures::store_image(project, &path)?;
        item["url"] = json!(url);
    }
    if let Some(objects) = item.get_mut("objects").and_then(V::as_array_mut) {
        ui.weak("这里编辑模板副本，不会改动已实例化的场景。");
        for object in objects {
            let id = st(object, "id").to_owned();
            let name = st(object, "name").to_owned();
            e::CollapsingHeader::new(name).id_salt(id).show(ui, |ui| {
                inspector::text(ui, object, "name", "图层名称", false);
                inspector::num(ui, object, "x", "X", 0., -100_000., 100_000., 1.);
                inspector::num(ui, object, "y", "Y", 0., -100_000., 100_000., 1.);
                inspector::check(ui, object, "visible", "可见", true);
            });
        }
    }
    Ok(())
}
