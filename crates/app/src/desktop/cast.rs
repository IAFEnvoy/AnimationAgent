use super::{job::Job, *};
use std::{collections::HashMap, sync::Arc};

type Overrides = HashMap<String, String>;
#[derive(Clone, Default)]
struct Preview {
    manual: Overrides,
    report: Arc<V>,
    error: String,
    ms: f32,
    pending: Option<Job<egui::ColorImage>>,
    texture: Option<egui::TextureHandle>,
}

// Run the real switch against just the affected inputs. Never mutate the live scene on error.
fn simulate(
    d: &Document,
    person: &V,
    model: &str,
    template: &V,
    manual: &Overrides,
) -> Result<(Document, V)> {
    let mut draft = Document::default();
    draft.p = json!({"actors":[person],"compositeCharacters":[template],"episodes":[{"scenes":[d.scene()]}]});
    let report = draft.cast_with_parts(st(person, "id"), model, manual)?;
    Ok((draft, report))
}

fn render(ui: &Ui, d: &Document, scene: V, ms: f32) -> Job<egui::ColorImage> {
    let root = d.root().to_owned();
    let mut p = json!({});
    for k in ["meta", "assets", "expressions", "backgrounds", "actors"] {
        p[k] = d.p[k].clone();
    }
    Job::spawn(ui.ctx(), move || {
        let aspect = crate::render::stage::Layout::for_project(&p)
            .aspect
            .clamp(0.1, 10.);
        let w = 480f32.min(360. * aspect);
        let (w, h) = (w.round() as u32, (w / aspect).round() as u32);
        let frame = evaluate(&root, &p, &scene, ms, false);
        let mut gpu = crate::render::Renderer::headless(w, h)?;
        gpu.draw(&root, &p, &frame);
        Ok(egui::ColorImage::from_rgba_unmultiplied(
            [w as usize, h as usize],
            &gpu.pixels()?,
        ))
    })
}

fn caption(o: &V) -> String {
    format!("{} · {}", st(o, "name"), st(o, "id"))
}

pub(super) fn panel(
    ui: &mut Ui,
    d: &Document,
    person: &V,
    model: &str,
    template: &V,
    active: &str,
) -> Option<(V, String)> {
    let key = ui.make_persistent_id((
        "cast-preview",
        &d.path,
        d.ep,
        d.sc,
        st(d.scene(), "id"),
        st(person, "id"),
        active,
        model,
        st(template, "id"),
    ));
    let mut cached = ui.data(|data| data.get_temp::<Preview>(key));
    let mut refresh = ui
        .small_button(if cached.is_some() {
            "刷新分件预览"
        } else {
            "预览切换 · 修正分件"
        })
        .clicked();
    if !refresh && cached.is_none() {
        return None;
    }
    let mut state = cached.take().unwrap_or_default();
    let mut draw = false;
    let mut apply = false;
    let mut close = false;
    ui.group(|ui| {
        if let Some(image) = state.pending.as_ref().and_then(Job::poll) {
            state.pending = None;
            match image {
                Ok(image) => {
                    state.texture = Some(ui.ctx().load_texture(
                        "cast-preview",
                        image,
                        egui::TextureOptions::LINEAR,
                    ))
                }
                Err(e) => state.error = e.to_string(),
            }
        }
        let report = &*state.report;
        if !report.is_null() {
            ui.strong(format!(
                "预计继承 {} 个动画 · 保留目标同名动画",
                report["copied"]
            ));
            let targets = arr(report, "targets");
            for part in arr(report, "parts").iter().filter(|p| p["root"] != true) {
                let src = st(part, "source");
                let old = state.manual.get(src).cloned();
                let mut choice = old.clone();
                let inferred = targets
                    .iter()
                    .find(|t| t["id"] == part["target"])
                    .map_or_else(|| "未匹配".to_owned(), caption);
                ui.label(format!("{} →", st(part, "name")))
                    .on_hover_text(src);
                egui::ComboBox::from_id_salt((key, src))
                    .selected_text(format!(
                        "{}：{inferred}",
                        if old.is_some() { "指定" } else { "自动" }
                    ))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut choice, None, "恢复自动匹配");
                        for t in targets {
                            let id = st(t, "id");
                            let taken = state.manual.iter().any(|(s, v)| s != src && v == id);
                            ui.add_enabled_ui(!taken, |ui| {
                                ui.selectable_value(&mut choice, Some(id.to_owned()), caption(t))
                            });
                        }
                    });
                if old != choice {
                    state.manual.remove(src);
                    if let Some(id) = choice {
                        state.manual.insert(src.to_owned(), id);
                    }
                    refresh = true;
                }
            }
            for warning in arr(report, "warnings") {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    warning.as_str().unwrap_or_default(),
                );
            }
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add(
                        egui::DragValue::new(&mut state.ms)
                            .range(0.0..=120000.)
                            .suffix(" ms"),
                    )
                    .changed()
                {
                    state.texture = None;
                    state.pending = None;
                }
                draw = ui
                    .add_enabled(state.pending.is_none(), egui::Button::new("渲染切换后画面"))
                    .clicked();
            });
            if state.pending.is_some() {
                ui.spinner();
            }
            if let Some(tex) = &state.texture {
                let size = tex.resolution_vec2();
                ui.image((tex.id(), size * (ui.available_width() / size.x).min(1.)));
            }
            apply = ui.button("按预览切换").clicked();
        }
        if !state.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &state.error);
        }
        ui.horizontal_wrapped(|ui| {
            if ui.small_button("重置映射").clicked() {
                state.manual.clear();
                refresh = true;
            }
            close = ui.small_button("取消预览").clicked();
        });
    });
    let mut result = None;
    if !close && (refresh || draw || apply) {
        state.error.clear();
        state.texture = None;
        state.pending = None;
        match simulate(d, person, model, template, &state.manual) {
            Err(e) => {
                state.error = e.to_string();
                state.report = Arc::new(V::Null);
            }
            Ok((mut draft, report)) => {
                if apply && report == *state.report {
                    result = Some((draft.scene_mut().take(), draft.object));
                    close = true;
                } else {
                    if apply {
                        state.error = "分件或动画已变化，请重新确认".into();
                    }
                    if draw {
                        state.pending = Some(render(ui, d, draft.scene_mut().take(), state.ms));
                    }
                    state.report = Arc::new(report);
                }
            }
        }
        ui.ctx().request_repaint();
    }
    ui.data_mut(|data| {
        if close {
            data.remove::<Preview>(key);
        } else {
            data.insert_temp(key, state);
        }
    });
    result
}

#[test]
fn preview_is_isolated_and_invalid_override_never_changes_scene() -> Result<()> {
    let person = json!({"id":"hero","models":[{"id":"b","characterId":"new"}]});
    let template = json!({"id":"new","rootCompositeId":"body","objects":[{"id":"body"}]});
    let scene = json!({"setup":{"objects":[{"id":"cast","extraInfo":{"kind":"actor_cast","actorId":"hero","modelId":"a"}},{"id":"old","parentId":"cast","extraInfo":{"kind":"cast_model","modelId":"a"}}]}});
    let mut d = Document::default();
    d.p = json!({"episodes":[{"scenes":[scene]}]});
    let (draft, _) = simulate(&d, &person, "b", &template, &Overrides::new())?;
    assert_eq!(draft.objs()[0]["extraInfo"]["modelId"], "b");
    assert!(
        simulate(
            &d,
            &person,
            "b",
            &template,
            &Overrides::from([("bad".into(), "bad".into())])
        )
        .is_err()
    );
    assert_eq!(d.scene(), &scene);
    Ok(())
}
