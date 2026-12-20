use super::{
    document::{Document, object, push, remap},
    editor::uid,
};
use crate::timeline::{arr, n, st};
use anyhow::{Context, Result, ensure};
use serde_json::{Value as V, json};
use std::collections::HashMap;

pub(crate) fn models(actor: &V) -> Vec<V> {
    if actor["models"].is_array() {
        return arr(actor, "models").to_vec();
    }
    let template = st(actor, "characterId");
    if template.is_empty() {
        Vec::new()
    } else {
        vec![json!({"id": template, "name": "默认模型", "characterId": template})]
    }
}

pub(crate) fn on_stage<'a>(scene: &'a V, actor: &str) -> Option<&'a V> {
    if actor.is_empty() {
        return None;
    }
    let matches = |o: &&V| o["extraInfo"]["actorId"] == actor;
    let objects = arr(&scene["setup"], "objects");
    objects
        .iter()
        .filter(matches)
        .find(|o| o["extraInfo"]["kind"] == "actor_cast")
        .or_else(|| objects.iter().find(matches))
}

pub(crate) fn speaker_actor<'a>(scene: &'a V, block: &'a V) -> &'a str {
    let actor = st(block, "actorId");
    if !actor.is_empty() {
        return actor;
    }
    arr(&scene["setup"], "objects")
        .iter()
        .find(|o| block["instanceId"].is_string() && o["id"] == block["instanceId"])
        .map_or("", |o| st(&o["extraInfo"], "actorId"))
}

pub(crate) fn bind(block: &mut V, actor: &str, instance: &str) {
    if actor.is_empty() {
        if let Some(fields) = block.as_object_mut() {
            fields.remove("actorId");
        }
    } else {
        block["actorId"] = json!(actor);
    }
    block["instanceId"] = json!(instance);
}

impl Document {
    pub(crate) fn cast_model(&mut self, actor_id: &str, model_id: &str) -> Result<()> {
        let actor = arr(&self.p, "actors")
            .iter()
            .find(|a| a["id"] == actor_id)
            .context("找不到人物")?;
        let variants = models(actor);
        let model = variants
            .iter()
            .find(|m| m["id"] == model_id)
            .context("找不到人物模型")?;
        let legacy_model = variants
            .iter()
            .find(|m| m["id"] == m["characterId"] && m["id"].is_string());
        let template = arr(&self.p, "compositeCharacters")
            .iter()
            .find(|t| t["id"] == model["characterId"])
            .context("找不到模型素材")?;
        let source = arr(template, "objects");
        let template_root = st(template, "rootCompositeId");
        ensure!(
            !template_root.is_empty() && source.iter().any(|o| o["id"] == template_root),
            "模型缺少根图层"
        );
        let actor_name = st(actor, "name").to_owned();
        let template_id = st(template, "id").to_owned();
        let existing = on_stage(self.scene(), actor_id).cloned();
        let cast_id = existing
            .as_ref()
            .map_or_else(uid, |o| st(o, "id").to_owned());
        let legacy = existing
            .as_ref()
            .filter(|o| o["extraInfo"]["kind"] != "actor_cast");
        let legacy_child = legacy.map_or_else(String::new, |_| uid());
        let existing_model = arr(&self.scene()["setup"], "objects")
            .iter()
            .find(|o| o["parentId"] == cast_id && o["extraInfo"]["modelId"] == model_id)
            .map(|o| st(o, "id").to_owned());
        let legacy_selected = legacy.is_some() && legacy_model.is_some_and(|m| m["id"] == model_id);
        let reused = existing_model.is_some() || legacy_selected;
        let model_root = if legacy_selected {
            legacy_child.clone()
        } else {
            existing_model.unwrap_or_else(uid)
        };
        let model_layers = if reused {
            Vec::new()
        } else {
            let mut ids: HashMap<_, _> = source
                .iter()
                .map(|o| (st(o, "id").to_owned(), uid()))
                .collect();
            ids.insert(template_root.to_owned(), model_root.clone());
            source
                .iter()
                .map(|object| {
                    let root = object["id"] == template_root;
                    let mut layer = object.clone();
                    remap(&mut layer, &ids);
                    layer["aaTemplateLayer"] = object["id"].clone();
                    if root {
                        layer["parentId"] = json!(cast_id);
                        layer["x"] = json!(0.);
                        layer["y"] = json!(0.);
                        layer["spawned"] = json!(true);
                        if !layer["extraInfo"].is_object() {
                            layer["extraInfo"] = json!({});
                        }
                        layer["extraInfo"]["kind"] = json!("cast_model");
                        layer["extraInfo"]["modelId"] = json!(model_id);
                        layer["extraInfo"]["characterId"] = json!(template_id);
                        layer["extraInfo"]
                            .as_object_mut()
                            .unwrap()
                            .remove("actorId");
                    }
                    layer
                })
                .collect::<Vec<_>>()
        };
        if let Some(old) = legacy {
            self.wrap_legacy_actor(old, actor_id, legacy_model, &legacy_child);
        } else if existing.is_none() {
            let mut root = self.make("composite", &actor_name);
            root["id"] = json!(cast_id);
            root["extraInfo"] = json!({"kind":"actor_cast", "actorId":actor_id});
            self.insert(root);
        }
        let scene = self.scene_mut();
        let objects = scene["setup"]["objects"]
            .as_array_mut()
            .context("场景缺少图层")?;
        let root = objects
            .iter_mut()
            .find(|o| o["id"] == cast_id)
            .context("场景缺少人物图层")?;
        root["extraInfo"]["modelId"] = json!(model_id);
        root["visible"] = json!(true);
        root["spawned"] = json!(true);
        if !model_layers.is_empty() {
            for key in ["childIds", "renderChain"] {
                push(root, key, json!(model_root));
            }
            objects.extend(model_layers);
        }
        for layer in objects
            .iter_mut()
            .filter(|o| o["parentId"] == cast_id && o["extraInfo"]["kind"] == "cast_model")
        {
            layer["visible"] = json!(layer["id"] == model_root);
        }
        if let Some(script) = scene["script"].as_array_mut() {
            for line in script.iter_mut().filter(|line| line["type"] == "dialogue") {
                if line["actorId"] == actor_id
                    || (line["actorId"].is_null() && line["instanceId"] == cast_id)
                {
                    bind(line, actor_id, &cast_id);
                }
            }
        }
        self.object = cast_id;
        Ok(())
    }

    // Move the existing visual subtree under the same stable object targeted by dialogue and actions.
    fn wrap_legacy_actor(&mut self, old: &V, actor_id: &str, model: Option<&V>, child_id: &str) {
        let root_id = st(old, "id");
        let mut body = old.clone();
        body["id"] = json!(child_id);
        body["parentId"] = json!(root_id);
        body["extraInfo"] = json!({"kind":"cast_model"});
        if let Some(model) = model {
            body["extraInfo"]["modelId"] = model["id"].clone();
            body["extraInfo"]["characterId"] = model["characterId"].clone();
        }
        body["spawned"] = json!(true);
        for field in ["x", "y", "rotation", "aaShearX"] {
            body[field] = json!(0.);
        }
        for field in ["scaleX", "scaleY", "alpha"] {
            body[field] = json!(1.);
        }
        body["flipX"] = json!(false);
        let mut root = object(
            "composite",
            st(old, "name"),
            n(old, "x", 0.),
            n(old, "y", 0.),
        );
        for field in [
            "id",
            "parentId",
            "scaleX",
            "scaleY",
            "rotation",
            "alpha",
            "zIndex",
            "visible",
            "spawned",
            "flipX",
            "transformOriginX",
            "transformOriginY",
            "aaShearX",
        ] {
            if let Some(value) = old.get(field) {
                root[field] = value.clone();
            }
        }
        root["childIds"] = json!([child_id]);
        root["renderChain"] = json!([child_id]);
        root["extraInfo"] = json!({"kind":"actor_cast", "actorId":actor_id});
        let layers = self.scene_mut()["setup"]["objects"].as_array_mut().unwrap();
        for layer in layers.iter_mut() {
            if layer["parentId"] == root_id {
                layer["parentId"] = json!(child_id);
            }
            if layer["id"] == root_id {
                *layer = root.clone();
            }
        }
        layers.push(body);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::create;

    fn fixture(path: &std::path::Path) -> Result<Document> {
        create(path)?;
        let mut doc = Document::open(path)?;
        doc.p["actors"] = json!([{"id":"hero", "name":"主角", "models":[
            {"id":"first", "name":"一阶段", "characterId":"model-1"},
            {"id":"second", "name":"二阶段", "characterId":"model-2"}
        ]}]);
        for (key, label) in [("model-1", "一阶段"), ("model-2", "二阶段")] {
            let model = object("text", label, 140., 220.);
            push(
                &mut doc.p,
                "compositeCharacters",
                json!({
                    "id":key, "name":label, "rootCompositeId":model["id"],
                    "renderChain":[model["id"]], "objects":[model]
                }),
            );
        }
        Ok(doc)
    }

    #[test]
    fn scene_cast_reuses_the_actor_and_keeps_dialogue_and_scene_choices() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("cast.aaproj");
        let mut doc = fixture(&path)?;
        let mut line = json!({"id":"line", "type":"dialogue", "text":"台词", "actions":[], "ttsConfig":{"duration":400}});
        bind(&mut line, "hero", "");
        push(doc.scene_mut(), "script", line);
        doc.save()?;
        let mut doc = Document::open(&path)?;
        assert_eq!(
            speaker_actor(doc.scene(), &doc.scene()["script"][0]),
            "hero"
        );
        assert!(on_stage(doc.scene(), "hero").is_none());
        doc.cast_model("hero", "first")?;
        let actor = doc.object.clone();
        let first = doc.objs().iter().find(|o| o["parentId"] == actor).unwrap()["id"].clone();
        let action = json!({"id":"move", "target":actor,"type":"move","slotIndex":0});
        push(&mut doc.scene_mut()["script"][0], "actions", action.clone());
        doc.cast_model("hero", "second")?;
        assert_eq!(doc.scene()["script"][0]["instanceId"], actor);
        assert_eq!(doc.scene()["script"][0]["ttsConfig"]["duration"], 400);
        assert_eq!(doc.scene()["script"][0]["actions"][0], action);
        assert_eq!(
            doc.objs()
                .iter()
                .filter(|o| o["parentId"] == actor && o["visible"] == true)
                .count(),
            1
        );
        assert_eq!(
            doc.objs().iter().find(|o| o["id"] == first).unwrap()["visible"],
            false
        );
        doc.cast_model("hero", "first")?;
        assert_eq!(doc.objs().len(), 3);
        assert_eq!(
            doc.objs().iter().find(|o| o["id"] == first).unwrap()["visible"],
            true
        );
        doc.select(0, 1);
        doc.cast_model("hero", "second")?;
        assert_ne!(doc.object, actor);
        doc.save()?;
        let mut doc = Document::open(&path)?;
        for (index, model) in [(0, "first"), (1, "second")] {
            doc.select(0, index);
            assert_eq!(
                on_stage(doc.scene(), "hero").unwrap()["extraInfo"]["modelId"],
                model
            );
        }
        Ok(())
    }

    #[test]
    fn legacy_actor_keeps_its_edited_layers_when_selecting_the_original_model() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut doc = fixture(&dir.path().join("legacy.aaproj"))?;
        doc.p["actors"][0] = json!({"id":"hero", "name":"主角", "characterId":"model-1"});
        let mut prior = object("composite", "主角", 835., 360.);
        prior["extraInfo"] = json!({"kind":"actor", "actorId":"hero"});
        let actor = prior["id"].clone();
        let mut child = object("text", "已编辑的图层", 5., 20.);
        child["parentId"] = actor.clone();
        let child_id = child["id"].clone();
        push(&mut prior, "childIds", child_id.clone());
        doc.insert(prior);
        push(&mut doc.scene_mut()["setup"], "objects", child);
        doc.cast_model("hero", "model-1")?;
        let root = on_stage(doc.scene(), "hero").unwrap();
        assert_eq!(root["id"], actor);
        assert_eq!(n(root, "x", 0.), 835.);
        let model_body = doc.objs().iter().find(|o| o["parentId"] == actor).unwrap();
        let edited = doc.objs().iter().find(|o| o["id"] == child_id).unwrap();
        assert_eq!(edited["parentId"], model_body["id"]);
        assert_eq!(model_body["extraInfo"]["modelId"], "model-1");
        assert_eq!(doc.objs().len(), 3);
        Ok(())
    }
}
