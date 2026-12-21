use super::*;
use super::{config::Import, job::Job, sync};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Arc,
};

#[derive(Clone)]
struct Draft {
    base: Option<V>,
    value: V,
    layer: String,
    source: String,
    structure: bool,
    confirm: Option<(V, V, Arc<sync::Plan>)>,
    preview: Option<(V, Job<Vec<u8>>)>,
    rendered: Option<(V, egui::TextureHandle, Arc<Vec<u8>>)>,
    ms: f32,
}
impl Draft {
    fn new(mut value: V, existing: bool) -> Self {
        let base = existing.then(|| value.clone());
        if !value.is_object() {
            let root = crate::document::object("composite", "根组合", 0., 0.);
            value = json!({"id":uid(),"name":"新人物模型","gender":"other","tags":[],"createdAt":now(),"rootCompositeId":root["id"],"renderChain":[root["id"]],"objects":[root]});
        }
        Self {
            base,
            value,
            layer: String::new(),
            source: String::new(),
            structure: true,
            confirm: None,
            preview: None,
            rendered: None,
            ms: 0.,
        }
    }
}

#[derive(Clone, Default)]
struct Panel {
    draft: Option<Draft>,
    config: Option<PathBuf>,
    base: Option<PathBuf>,
    import: Option<Arc<Import>>,
    status: String,
}

pub(super) fn panel(ui: &mut Ui, d: &mut Document) {
    ui.strong("人物模型工作台 · 独立草稿");
    {
        let key = egui::Id::unique(("character-draft", d.asset_path()));
        let mut panel = ui
            .ctx()
            .data_mut(|data| data.remove_temp::<Panel>(key).unwrap_or_default());
        draw_panel(ui, d, &mut panel);
        ui.ctx().data_mut(|data| data.insert_temp(key, panel));
    }
}

fn draw_panel(ui: &mut Ui, d: &mut Document, panel: &mut Panel) {
    if panel.draft.is_none() {
        ui.horizontal_wrapped(|ui| {
            if ui.button("＋ 空白草稿").clicked() {
                panel.draft = Some(Draft::new(V::Null, false));
            }
            if ui
                .add_enabled(!d.object.is_empty(), egui::Button::new("从场景选区建草稿"))
                .clicked()
            {
                match character_template(d.scene(), &d.object) {
                    Ok(value) => panel.draft = Some(Draft::new(value, false)),
                    Err(err) => panel.status = err.to_string(),
                }
            }
            ui.menu_button("编辑已有模型", |ui| {
                let templates = arr(&d.p, "compositeCharacters");
                if templates.is_empty() {
                    ui.weak("暂无人物模型");
                }
                for t in templates {
                    if ui.button(st(t, "name")).clicked() {
                        panel.draft = Some(Draft::new(t.clone(), true));
                        ui.close();
                    }
                }
            });
        });
        ui.collapsing("导入 Animate config.json", |ui| import_ui(ui, d, panel));
    }
    if let Some(mut draft) = panel.draft.take() {
        panel.status.clear();
        match edit(ui, d, &mut draft) {
            Ok(true) => panel.status = "已关闭草稿".into(),
            Ok(false) => panel.draft = Some(draft),
            Err(err) => {
                panel.status = err.to_string();
                panel.draft = Some(draft);
            }
        }
    }
    if !panel.status.is_empty() {
        ui.label(&panel.status);
    }
}

fn import_ui(ui: &mut Ui, d: &Document, panel: &mut Panel) {
    let mut rescan = false;
    ui.horizontal_wrapped(|ui| {
        if ui.button("选配置 JSON").clicked()
            && let Some(file) = rfd::FileDialog::new()
                .add_filter("JSON", &["json"])
                .pick_file()
        {
            panel.base = file.parent().map(Path::to_owned);
            panel.config = Some(file);
            rescan = true;
        }
        if panel.config.is_some()
            && ui.button("更换素材根目录").clicked()
            && let Some(path) = rfd::FileDialog::new().pick_folder()
        {
            panel.base = Some(path);
            rescan = true;
        }
        rescan |= panel.config.is_some() && ui.button("重新扫描").clicked();
    });
    if let Some(path) = &panel.config {
        ui.weak(path.display().to_string());
    }
    if let Some(path) = &panel.base {
        ui.weak(format!("素材目录：{}", path.display()));
    }
    if rescan && let (Some(path), Some(base)) = (&panel.config, &panel.base) {
        panel.import = None;
        match Import::read(path, base) {
            Ok(import) => {
                panel.status.clear();
                panel.import = Some(Arc::new(import));
            }
            Err(err) => panel.status = format!("导入配置失败：{err:#}"),
        }
    }
    if let Some(import) = &panel.import {
        if !import.missing.is_empty() {
            ui.label(format!(
                "有 {} 项缺失或不明确，未修改工程",
                import.missing.len()
            ));
            egui::ScrollArea::vertical()
                .id_salt("missing-config")
                .max_height(180.)
                .show(ui, |ui| {
                    for item in &import.missing {
                        ui.label(item);
                    }
                });
        } else if ui
            .button("复制素材并打开草稿")
            .on_hover_text("素材先复制至项目；放弃草稿不删除磁盘文件")
            .clicked()
        {
            match import.template(|file| copy_image(&d.asset_path(), file)) {
                Ok(value) => {
                    panel.draft = Some(Draft::new(value, false));
                    panel.import = None;
                    panel.status.clear();
                }
                Err(err) => panel.status = format!("复制素材失败：{err:#}"),
            }
        }
    }
}

pub(super) fn copy_image(project: &Path, file: &Path) -> Result<String> {
    image::image_dimensions(file)?;
    let ext = file
        .extension()
        .and_then(|e| e.to_str())
        .context("缺少素材扩展名")?;
    write_asset(project, &fs::read(file)?, ext)
}

fn edit(ui: &mut Ui, d: &mut Document, draft: &mut Draft) -> Result<bool> {
    ui.weak("编辑仅影响此草稿。保存后供新实例使用，已上场模型不会被覆盖。");
    text(ui, &mut draft.value, "name", "模型名称", false);
    choice(
        ui,
        &mut draft.value,
        "gender",
        "性别",
        &[("male", "男"), ("female", "女"), ("other", "其他／未指定")],
    );
    ui.collapsing("图层与命名诊断", |ui| layers(ui, d, draft))
        .body_returned
        .transpose()?;
    ui.collapsing("跨人物复制", |ui| sync_ui(ui, &d.p, draft))
        .body_returned
        .transpose()?;
    ui.collapsing("独立预览与封面", |ui| preview_ui(ui, d, draft))
        .body_returned
        .transpose()?;
    let mut discard = false;
    let save = ui
        .horizontal_wrapped(|ui| {
            let save = ui.button("保存模型草稿").clicked();
            ui.menu_button("放弃草稿…", |ui| {
                if ui.button("确认放弃未保存编辑").clicked() {
                    discard = true;
                    ui.close();
                }
            });
            save
        })
        .inner;
    if save {
        save_draft(&mut d.p, draft)?;
        return Ok(true);
    }
    Ok(discard)
}

fn save_draft(project: &mut V, draft: &Draft) -> Result<()> {
    sync::validate(&draft.value)?;
    ensure!(
        !st(&draft.value, "name").trim().is_empty(),
        "模型名称不能为空"
    );
    if let Some(base) = &draft.base {
        let original = project["compositeCharacters"]
            .as_array_mut()
            .and_then(|a| a.iter_mut().find(|t| t["id"] == base["id"]))
            .context("原模型已被移除，不能覆盖")?;
        ensure!(*original == *base, "原模型已在别处修改，请放弃后重新打开");
        *original = draft.value.clone();
    } else {
        push(project, "compositeCharacters", draft.value.clone());
    }
    Ok(())
}

fn recommended() -> BTreeMap<&'static str, BTreeSet<&'static str>> {
    let mut names = BTreeMap::<_, BTreeSet<_>>::new();
    for name in [
        "身体",
        "头部",
        "表情",
        "面部",
        "头发",
        "左上臂",
        "左下臂",
        "右上臂",
        "右下臂",
        "左臂",
        "右臂",
        "左大腿",
        "左小腿",
        "右大腿",
        "右小腿",
        "左腿",
        "右腿",
    ] {
        names.entry(name).or_default();
    }
    for p in crate::motion::system_presets() {
        for e in arr(p, "expectedTargets") {
            let name = st(e, "recommendedName");
            if !name.is_empty() && name != "_self" {
                names.entry(name).or_default().extend(
                    arr(e, "fallbackNames")
                        .iter()
                        .filter_map(V::as_str)
                        .filter(|word| !word.is_empty() && *word != "_self"),
                );
            }
        }
    }
    names
}

fn named<'a>(objects: &'a [V], name: &str) -> Vec<&'a V> {
    let mut matches = objects
        .iter()
        .filter(|o| o["alias"] == name)
        .collect::<Vec<_>>();
    if matches.is_empty() {
        matches.extend(objects.iter().filter(|o| o["name"] == name));
    }
    matches
}

fn layers(ui: &mut Ui, d: &Document, draft: &mut Draft) -> Result<()> {
    let mut locate = false;
    let refs = arr(&draft.value, "objects");
    let aliases = refs
        .iter()
        .map(sync::part_name)
        .filter(|s| !s.is_empty())
        .collect::<BTreeSet<_>>();
    for alias in aliases {
        let group = refs
            .iter()
            .filter(|o| sync::part_name(o) == alias)
            .collect::<Vec<_>>();
        if group.len() > 1 {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("重名：{alias}"));
                for o in group {
                    if ui
                        .small_button(format!("{} · {}", st(o, "name"), st(o, "id")))
                        .clicked()
                    {
                        draft.layer = st(o, "id").into();
                        locate = true;
                    }
                }
            });
        }
    }
    let mut fix = None;
    let names = recommended();
    let mut hit = 0;
    egui::CollapsingHeader::new("推荐名覆盖与修正").show(ui, |ui| {
        for (name, fallback) in &names {
            let exact = named(refs, name);
            let direct = exact.len() == 1;
            let fallback = exact
                .is_empty()
                .then(|| {
                    fallback
                        .iter()
                        .map(|n| named(refs, n))
                        .find(|v| !v.is_empty())
                        .unwrap_or_default()
                })
                .unwrap_or_default();
            hit += usize::from(direct);
            ui.horizontal_wrapped(|ui| {
                ui.label(format!(
                    "{name} · {}",
                    if direct {
                        "已覆盖"
                    } else if exact.len() > 1 || fallback.len() > 1 {
                        "歧义"
                    } else if fallback.len() == 1 {
                        "仅备用名匹配"
                    } else {
                        "缺失"
                    }
                ));
                for o in exact.iter().chain(fallback.iter()) {
                    if ui.small_button(st(o, "name")).clicked() {
                        draft.layer = st(o, "id").into();
                        locate = true;
                    }
                }
                if !direct && exact.is_empty() {
                    let current = refs.iter().find(|o| o["id"] == draft.layer).or_else(|| {
                        if let [only] = &fallback[..] {
                            Some(*only)
                        } else {
                            None
                        }
                    });
                    if let Some(o) = current {
                        let id = st(o, "id");
                        if ui
                            .small_button(format!("将「{}」别名修正为 {name}", st(o, "name")))
                            .clicked()
                        {
                            fix = Some((id.to_owned(), *name));
                        }
                    }
                }
            });
        }
        ui.weak(format!(
            "精确覆盖 {hit}/{}。先选图层可为缺失的推荐名指定部件。",
            names.len()
        ));
    });
    let root = st(&draft.value, "rootCompositeId").to_owned();
    let objects = draft.value["objects"]
        .as_array_mut()
        .context("模型缺少图层")?;
    if let Some((id, name)) = fix
        && let Some(o) = objects.iter_mut().find(|o| o["id"] == id)
    {
        o["alias"] = json!(name);
        draft.layer = id;
        locate = true;
    }
    egui::ScrollArea::vertical()
        .id_salt("draft-layer-list")
        .max_height(160.)
        .show(ui, |ui| {
            for o in objects.iter() {
                let id = st(o, "id");
                let r = ui.selectable_value(
                    &mut draft.layer,
                    id.to_owned(),
                    format!(
                        "{} · {} [{}]",
                        st(o, "name"),
                        sync::part_name(o),
                        st(o, "type")
                    ),
                );
                if locate && draft.layer == id {
                    r.scroll_to_me(Some(egui::Align::Center));
                }
            }
        });
    if let Some(o) = objects.iter_mut().find(|o| o["id"] == draft.layer) {
        ui.label(format!("已定位：{}", st(o, "name")));
        text(ui, o, "name", "部件名称", false);
        text(ui, o, "alias", "部件别名", false);
        crate::inspector::geometry(ui, o);
        if o["type"] == "expression"
            && let Some(next) = expression::picker(ui, &d.p, d.root(), st(o, "refId"))
        {
            o["refId"] = json!(next);
        }
        if o["type"] == "symbol" {
            let key = o["currentMaterialId"].clone();
            if let Some(m) = o["materials"]
                .as_array_mut()
                .and_then(|a| a.iter_mut().find(|m| m["id"] == key))
            {
                ui.collapsing("当前元件素材和帧", |ui| {
                    frames(ui, &d.asset_path(), m, false)
                })
                .body_returned
                .transpose()?;
            }
        }
    }
    if let Some(parent) = objects
        .iter()
        .find(|o| o["id"] == draft.layer && o["type"] == "composite")
        .map(|o| st(o, "id").to_owned())
        .or_else(|| {
            objects
                .iter()
                .any(|o| o["id"] == root && o["type"] == "composite")
                .then_some(root)
        })
    {
        let group = ui.button("＋ 子组合").clicked();
        let image = ui
            .button("＋ 子图片")
            .clicked()
            .then(|| {
                rfd::FileDialog::new()
                    .add_filter("图片", &["png", "jpg", "jpeg", "gif", "webp"])
                    .pick_file()
            })
            .flatten();
        if group || image.is_some() {
            let mut layer = if let Some(file) = image {
                let name = file.file_stem().unwrap_or_default().to_string_lossy();
                let (w, h) = image::image_dimensions(&file)?;
                let url = copy_image(&d.asset_path(), &file)?;
                let material = uid();
                let mut layer = crate::document::object("symbol", &name, 0., 0.);
                layer["width"] = json!(w);
                layer["height"] = json!(h);
                layer["materials"] = json!([{"id":material,"name":name,"url":url,"type":"static"}]);
                layer["currentMaterialId"] = json!(material);
                layer
            } else {
                crate::document::object("composite", "组合", 0., 0.)
            };
            layer["parentId"] = json!(parent);
            let group = objects.iter_mut().find(|o| o["id"] == parent).unwrap();
            for key in ["childIds", "renderChain"] {
                push(group, key, layer["id"].clone());
            }
            draft.layer = st(&layer, "id").to_owned();
            objects.push(layer);
        }
    }
    Ok(())
}

fn sync_ui(ui: &mut Ui, p: &V, draft: &mut Draft) -> Result<()> {
    let candidates = arr(p, "compositeCharacters")
        .iter()
        .filter(|t| t["id"] != draft.value["id"])
        .collect::<Vec<_>>();
    let source = candidates.iter().find(|t| t["id"] == draft.source).copied();
    egui::ComboBox::from_id_salt("sync-source")
        .selected_text(source.map_or("选择来源模型", |o| st(o, "name")))
        .show_ui(ui, |ui| {
            for t in candidates {
                ui.selectable_value(&mut draft.source, st(t, "id").to_owned(), st(t, "name"));
            }
        });
    if ui
        .checkbox(
            &mut draft.structure,
            "复制骨架结构和动画（不勾选则只复制动画）",
        )
        .changed()
    {
        draft.confirm = None;
    }
    if ui
        .add_enabled(source.is_some(), egui::Button::new("预览匹配与覆盖"))
        .clicked()
        && let Some(source) = source
    {
        draft.confirm = None;
        let plan = sync::plan(source, &draft.value, draft.structure)?;
        draft.confirm = Some((source.clone(), draft.value.clone(), Arc::new(plan)));
    }
    if let Some((from, original, report)) = &draft.confirm
        && source == Some(from)
        && &draft.value == original
    {
        ui.label(format!(
            "复制 {} 个动画，覆盖 {} 个目标动画；重建 {} 个原组合。",
            report.copied, report.replaced, report.old_groups
        ));
        egui::ScrollArea::vertical()
            .id_salt("sync-report")
            .max_height(220.)
            .show(ui, |ui| {
                for (label, rows) in [
                    ("映射", &report.matched),
                    ("来源未匹配", &report.source_only),
                    ("目标未匹配（保留部件）", &report.target_only),
                    ("跳过／裁剪", &report.skipped),
                ] {
                    ui.strong(format!("{label} · {}", rows.len()));
                    for row in rows {
                        ui.label(row);
                    }
                }
            });
        if ui.button("确认应用到草稿").clicked() {
            draft.value = report.result.clone();
            draft.confirm = None;
        }
    }
    Ok(())
}

const SIZE: u32 = 384;
fn preview_ui(ui: &mut Ui, d: &Document, draft: &mut Draft) -> Result<()> {
    if let Some((source, job)) = &draft.preview
        && let Some(result) = job.poll()
    {
        let source = source.clone();
        draft.preview = None;
        let rgba = result?;
        let image = egui::ColorImage::from_rgba_unmultiplied([SIZE as usize; 2], &rgba);
        let tex = ui.ctx().load_texture(
            "draft-character-preview",
            image,
            egui::TextureOptions::LINEAR,
        );
        draft.rendered = Some((source, tex, Arc::new(rgba)));
    }
    ui.add(
        egui::DragValue::new(&mut draft.ms)
            .range(0.0..=120000.0)
            .suffix(" ms")
            .prefix("预览时点 "),
    );
    if ui
        .add_enabled(draft.preview.is_none(), egui::Button::new("渲染当前草稿"))
        .clicked()
    {
        let p = d.p.clone();
        let root = d.root().to_owned();
        let value = draft.value.clone();
        let ms = draft.ms;
        let job = Job::spawn(ui.ctx(), move || render_preview(&root, &p, &value, ms));
        draft.preview = Some((draft.value.clone(), job));
    }
    if draft.preview.is_some() {
        ui.spinner();
    }
    if let Some((source, tex, bytes)) = &draft.rendered {
        ui.image((
            tex.id(),
            egui::Vec2::splat(ui.available_width().clamp(32., SIZE as f32)),
        ));
        if ui
            .add_enabled(source == &draft.value, egui::Button::new("用此预览作封面"))
            .clicked()
        {
            use image::ImageEncoder;
            let mut png = vec![];
            image::codecs::png::PngEncoder::new(&mut png).write_image(
                bytes,
                SIZE,
                SIZE,
                image::ExtendedColorType::Rgba8,
            )?;
            draft.value["thumbnailPath"] = json!(write_asset(&d.asset_path(), &png, "png")?);
        }
    }
    let cover = st(&draft.value, "thumbnailPath");
    if !cover.is_empty() {
        expression::thumb(ui, d.root(), cover, 80.);
    }
    if ui.button("选择封面图片").clicked()
        && let Some(file) = rfd::FileDialog::new()
            .add_filter("图片", &["png", "jpg", "jpeg", "gif", "webp"])
            .pick_file()
    {
        draft.value["thumbnailPath"] = json!(copy_image(&d.asset_path(), &file)?);
    }
    if !st(&draft.value, "thumbnailPath").is_empty() && ui.button("清除封面").clicked() {
        draft.value.as_object_mut().unwrap().remove("thumbnailPath");
    }
    Ok(())
}

fn render_preview(root: &Path, p: &V, t: &V, ms: f32) -> Result<Vec<u8>> {
    let scene = json!({"setup":{"objects":t["objects"],"renderChain":t["renderChain"]}});
    let mut frame = evaluate(root, p, &scene, ms, false);
    let mut bounds: Option<(f32, f32, f32, f32)> = None;
    for (i, o) in
        frame.objects.iter().enumerate().filter(|(_, o)| {
            o["type"] != "composite" && o["visible"] != false && o["spawned"] != false
        })
    {
        let transform = world_transform(&frame.objects, i);
        let (w, h) = (n(o, "width", 1.) / 2., n(o, "height", 1.) / 2.);
        for (x, y) in [(-w, -h), (w, -h), (-w, h), (w, h)] {
            let [x, y] = transform.xy(x, y);
            bounds = Some(bounds.map_or((x, y, x, y), |(l, t, r, b)| {
                (l.min(x), t.min(y), r.max(x), b.max(y))
            }));
        }
    }
    let (l, t, r, b) = bounds.unwrap_or((-100., -100., 100., 100.));
    let side = (r - l).max(b - t).max(1.) * 1.2;
    frame.camera = json!({"width":side,"height":side,"x":(l+r)/2.,"y":(t+b)/2.,"zoom":1});
    let mut render = crate::render::Renderer::headless(SIZE, SIZE)?;
    render.draw(root, p, &frame);
    render.pixels()
}

#[test]
fn naming_prefers_alias_and_keeps_ambiguity_visible() {
    let layers = [
        json!({"id":"a","alias":"头"}),
        json!({"id":"b","alias":"头"}),
        json!({"id":"c","name":"头"}),
    ];
    assert_eq!(named(&layers, "头").len(), 2);
    assert!(!recommended().is_empty());
    let draft = Draft::new(V::Null, false);
    assert_eq!(
        draft.value["objects"][0]["id"],
        draft.value["rootCompositeId"]
    );
    assert!(draft.base.is_none());
}

#[test]
fn draft_save_does_not_clobber_a_concurrent_template_edit() -> Result<()> {
    let blank = Draft::new(V::Null, false);
    let mut project = json!({"episodes":[{"scenes":[{"id":"unrelated"}]}]});
    save_draft(&mut project, &blank)?;
    let mut draft = Draft::new(project["compositeCharacters"][0].clone(), true);
    draft.value["gender"] = json!("female");
    assert_eq!(project["compositeCharacters"][0]["gender"], "other");
    project["compositeCharacters"][0]["name"] = json!("在别处修改");
    assert!(save_draft(&mut project, &draft).is_err());
    assert_eq!(project["compositeCharacters"][0]["name"], "在别处修改");
    assert_eq!(project["episodes"][0]["scenes"][0]["id"], "unrelated");
    Ok(())
}
