//! Expression changes use the existing sequence track: the setup reference stays
//! independent, and previews, dialogue overrides and exported presets use the same clock.
use super::*;
use egui::Ui;

#[derive(Clone, Default)]
pub(super) struct Link {
    target: String,
    asset: String,
}
fn faces<'a>(objects: &'a [V], root: &str) -> Vec<&'a V> {
    objects
        .iter()
        .filter(|o| {
            o["type"] == "expression" && !st(o, "id").is_empty() && within(objects, o, root)
        })
        .collect()
}
fn options(catalog: &V) -> Vec<(&str, &str)> {
    let mut entries = catalog
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(id, a)| !id.is_empty() && a.is_object())
        .map(|(id, a)| {
            let name = st(a, "name");
            (
                id.as_str(),
                if name.is_empty() { id.as_str() } else { name },
            )
        })
        .collect::<Vec<_>>();
    entries.sort_by_key(|&(id, name)| (name, id));
    entries
}
fn select(ui: &mut Ui, label: &str, current: &mut String, items: &[(&str, &str)], empty: &str) {
    let name = items
        .iter()
        .find(|v| v.0 == current.as_str())
        .map_or(empty, |v| v.1);
    egui::ComboBox::from_id_salt(label)
        .selected_text(format!("{label}  {name}"))
        .show_ui(ui, |ui| {
            ui.selectable_value(current, String::new(), empty);
            for &(id, name) in items {
                ui.push_id(id, |ui| {
                    ui.selectable_value(current, id.to_owned(), name)
                        .on_hover_text(id)
                });
            }
        });
}
impl Link {
    pub(super) fn picker(&mut self, ui: &mut Ui, objects: &[V], root: &str, catalog: &V) {
        let layers = faces(objects, root);
        let assets = options(catalog);
        if layers.is_empty() || assets.is_empty() {
            *self = Self::default();
            return;
        }
        if !layers.iter().any(|o| o["id"] == self.target) {
            self.target = st(layers[0], "id").into();
            self.asset.clear();
        }
        if !assets.iter().any(|a| a.0 == self.asset) {
            self.asset.clear();
        }
        ui.horizontal_wrapped(|ui| {
            select(ui, "联动表情", &mut self.asset, &assets, "仅动作");
            if !self.asset.is_empty() && layers.len() > 1 {
                let title = layers
                    .iter()
                    .find(|o| o["id"] == self.target)
                    .map_or("", |o| st(o, "name"));
                egui::ComboBox::from_id_salt("quick-face-layer")
                    .selected_text(format!("表情层  {title}"))
                    .show_ui(ui, |ui| {
                        for o in &layers {
                            let id = st(o, "id");
                            ui.selectable_value(
                                &mut self.target,
                                id.into(),
                                format!("{} · {id}", st(o, "name")),
                            );
                        }
                    });
            }
        });
        if !self.asset.is_empty() {
            ui.weak("点击下方动作同时添加表情轨。播放时切换表情，不改初始素材。");
        }
    }
    pub(super) fn active(&self) -> bool {
        !self.asset.is_empty()
    }
    pub(super) fn validate(&self, objects: &[V], root: &str, catalog: &V) -> Result<()> {
        ensure!(
            faces(objects, root).iter().any(|o| o["id"] == self.target),
            "联动表情层已移除或不属于当前对象"
        );
        let asset = &catalog[&self.asset];
        ensure!(asset.is_object(), "联动表情素材已移除");
        Ok(())
    }
    pub(super) fn bind(&self, objects: &[V], root: &str, catalog: &V, item: &V) -> Result<V> {
        let mut anim = super::bind(objects, root, item)?;
        if !self.active() {
            return Ok(anim);
        }
        self.validate(objects, root, catalog)?;
        let asset = &catalog[&self.asset];
        let name = st(asset, "name");
        let label = if name.is_empty() { &self.asset } else { name };
        anim["name"] = json!(format!("{} · {label}", st(item, "name")));
        push(
            &mut anim,
            "tracks",
            json!({"trackType":"frame_sequence","targetObjectId":if self.target==root{"_self"}else{self.target.as_str()},"assetId":self.asset,"duration":item["duration"],"loop":item["loop"]}),
        );
        Ok(anim)
    }
}

pub(super) fn edit_asset(ui: &mut Ui, t: &mut V, objects: &[V], root: &str, catalog: &V) {
    if t["trackType"] != "frame_sequence" {
        return;
    }
    let target = match st(t, "targetObjectId") {
        "" | "_self" => root,
        id => id,
    };
    if !objects
        .iter()
        .any(|o| o["id"] == target && o["type"] == "expression")
    {
        return;
    }
    let id = st(t, "assetId").to_owned();
    if !id.is_empty() && !catalog[&id].is_object() {
        ui.colored_label(egui::Color32::YELLOW, "表情素材已失效，请重新选择");
    }
    let mut next = id.clone();
    select(ui, "表情", &mut next, &options(catalog), "沿用图层表情");
    if next != id {
        if next.is_empty() {
            t.as_object_mut().unwrap().remove("assetId");
        } else {
            t["assetId"] = json!(next);
        }
    }
}

fn apply_current(owner: &mut V, catalog: &V, quick: &str) -> Result<()> {
    let item = library::quick()
        .iter()
        .find(|a| a["id"] == quick)
        .context("快捷动作不存在")?;
    let root = st(owner, "id");
    let link = Link {
        target: root.into(),
        asset: st(owner, "refId").into(),
    };
    ensure!(link.active(), "请先选择表情素材");
    let mut anim = link.bind(std::slice::from_ref(owner), root, catalog, item)?;
    anim["name"] = json!(draft::unique_name(owner, st(&anim, "name")));
    presets::install(owner, anim, false)?;
    // Only retire starts created by this picker. Keep user-authored starts and
    // the definitions themselves (they may still be referenced by the script).
    let starts = draft::starts_mut(owner);
    let mut new = starts.pop().expect("install appends a unique animation");
    new["aaExpressionQuick"] = json!(true);
    starts.retain(|start| start["aaExpressionQuick"] != true);
    starts.push(new);
    Ok(())
}

pub(in crate::desktop) fn inspector(ui: &mut Ui, owner: &mut V, catalog: &V, changed: bool) {
    let key = ui.scope_id().with(("expression-quick", st(owner, "id")));
    let mut action = ui.data(|d| d.get_temp::<String>(key).unwrap_or_default());
    let choices = library::quick()
        .iter()
        .map(|a| (st(a, "id"), st(a, "name")))
        .collect::<Vec<_>>();
    select(ui, "联动动作", &mut action, &choices, "仅替换表情");
    if changed
        && action.is_empty()
        && let Some(starts) = owner.get_mut("initialAnimations").and_then(V::as_array_mut)
    {
        starts.retain(|start| start["aaExpressionQuick"] != true);
    }
    if !action.is_empty() {
        ui.weak("换表情时切换联动动作，保留原动画定义。");
        let apply = ui.button("为当前表情添加动作").clicked();
        if (changed || apply)
            && let Err(err) = apply_current(owner, catalog, &action)
        {
            ui.colored_label(egui::Color32::YELLOW, err.to_string());
        }
    }
    ui.data_mut(|d| d.insert_temp(key, action));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;
    fn catalog() -> V {
        json!({"happy":{"id":"happy","name":"开心"},"sad":{"id":"sad","name":"难过"}})
    }
    fn face() -> V {
        json!({"id":"face","type":"expression","name":"脸","refId":"happy"})
    }
    fn link() -> Link {
        Link {
            target: "face".into(),
            asset: "sad".into(),
        }
    }
    #[test]
    fn disabled_link_keeps_all_legacy_shortcuts() -> Result<()> {
        let objects = [json!({"id":"solo","type":"prop"})];
        for item in library::quick() {
            let a = Link::default().bind(&objects, "solo", &V::Null, item)?;
            let old = bind(&objects, "solo", item)?;
            for field in ["name", "duration", "loop", "fillMode", "tracks"] {
                assert_eq!(a[field], old[field]);
            }
        }
        Ok(())
    }
    #[test]
    fn expression_self_and_child_tracks_roundtrip() -> Result<()> {
        let mut child = face();
        child["parentId"] = json!("hero");
        let objects = [json!({"type":"composite","id":"hero"}), child];
        for root in ["face", "hero"] {
            for item in library::quick() {
                let a = link().bind(&objects, root, &catalog(), item)?;
                let track = &a["tracks"][1];
                assert_eq!(a["tracks"][0]["targetObjectId"], "_self");
                assert_eq!(
                    track["targetObjectId"],
                    if root == "face" { "_self" } else { "face" }
                );
                assert_eq!(track["assetId"], "sad");
                assert_eq!(track["duration"], item["duration"]);
                assert_eq!(track["loop"], item["loop"]);
                let saved = preset(&objects, root, &a)?;
                let restored = bind(&objects, root, &saved)?;
                assert!(arr(&restored, "tracks").contains(track));
            }
        }
        assert_eq!(objects[1]["refId"], "happy");
        Ok(())
    }
    #[test]
    fn refuses_foreign_non_expression_and_missing_assets() {
        let objects = [json!({"id":"hero"}), face()];
        assert!(link().validate(&objects, "hero", &catalog()).is_err());
        assert!(link().validate(&objects, "face", &V::Null).is_err());
        assert!(
            link()
                .validate(&[json!({"id":"face","type":"prop"})], "face", &catalog())
                .is_err()
        );
    }
    #[test]
    fn picker_replaces_only_its_own_start_and_preserves_definitions() -> Result<()> {
        let mut o = face();
        o["initialAnimations"] = json!([{"name":"idle"}]);
        let before = o.clone();
        assert!(apply_current(&mut o, &V::Null, "quick-nod").is_err());
        assert_eq!(o, before);
        for _ in 0..2 {
            apply_current(&mut o, &catalog(), "quick-nod")?;
        }
        assert_eq!(o["animations"].as_object().unwrap().len(), 2);
        assert_eq!(arr(&o, "initialAnimations").len(), 2);
        assert_eq!(o["initialAnimations"][0], before["initialAnimations"][0]);
        assert_eq!(o["initialAnimations"][1]["name"], "点头 · 开心 2");
        Ok(())
    }
    #[test]
    fn linked_draft_is_one_undo_step_and_only_changes_playback() -> Result<()> {
        let mut doc = Document::default();
        doc.p = json!({"expressions":catalog(),"episodes":[{"id":"ep","scenes":[{"id":"scene","setup":{"objects":[face()],"camera":{}},"script":[]}]}]});
        let mut draft = draft::Draft::new(&doc, 0);
        let before = draft.data.clone();
        let a = link().bind(doc.objs(), "face", &catalog(), &library::quick()[0])?;
        presets::install(&mut draft.data.owner, a, false)?;
        draft.record(before, None);
        assert!(draft.history(false));
        assert!(!draft.dirty());
        assert!(draft.history(true));
        assert!(doc.objs()[0]["animations"].is_null());
        draft.apply(&mut doc)?;
        for (setup, id) in [(true, "happy"), (false, "sad")] {
            let frame = evaluate(doc.root(), &doc.p, doc.scene(), 100., setup);
            assert_eq!(
                frame.objects.iter().find(|o| o["id"] == "face").unwrap()["refId"],
                id
            );
        }
        assert_eq!(doc.objs()[0]["refId"], "happy");
        Ok(())
    }
}
