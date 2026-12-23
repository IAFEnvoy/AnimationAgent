use super::*;
use crate::{document::Document, project::cast, timeline::arr};
use std::collections::{HashMap, HashSet};

pub(super) fn inspect_spec() -> V {
    tool(
        "inspect_character_model",
        "List actor IDs and project model template IDs (no arguments), inspect one template's layer hierarchy (template), or inspect an actor's model variants and optional scene cast state (actor, optional scene). Use exact IDs. With actor + scene + model, preview a switch and inspect mapping.parts, targets and warnings. Optional part_map maps source scene part IDs to destination template part IDs.",
        json!({"actor":string_schema(),"scene":string_schema(),"template":string_schema(),"model":string_schema(),"part_map":{"type":"object","additionalProperties":{"type":"string"}}}),
        &[],
    )
}

pub(super) fn edit_spec() -> V {
    tool(
        "apply_character_model",
        "Cast or switch an actor to an existing model variant with op=cast (requires model; optional part_map as in inspect_character_model preview), or hide the actor with op=hide (omit model). Changes only the named scene, retains the actor's existing instance ID and dialogue/actions when switching or hiding, and does not change shared bindings/templates. Use revision and scene_revision from inspect_character_model for this actor and scene.",
        json!({"scene":string_schema(),"actor":string_schema(),"model":string_schema(),"part_map":{"type":"object","additionalProperties":{"type":"string"}},"revision":string_schema(),"scene_revision":string_schema(),"op":{"type":"string","enum":["cast","hide"]}}),
        &["scene", "actor", "revision", "scene_revision", "op"],
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Inspection {
    actor: Option<String>,
    scene: Option<String>,
    template: Option<String>,
    model: Option<String>,
    #[serde(default)]
    part_map: HashMap<String, String>,
}

pub(super) fn inspect(project: &V, args: &V) -> Result<V> {
    let Inspection {
        actor,
        scene,
        template,
        model,
        part_map,
    } = serde_json::from_value(args.clone())?;
    ensure!(
        model.is_none() || (actor.is_some() && scene.is_some()),
        "预览需要人物和场景"
    );
    ensure!(part_map.is_empty() || model.is_some(), "映射预览需要模型");
    let mut result = match (actor, scene, template) {
        (None, None, None) => {
            let actors: Vec<_> = arr(project, "actors").iter().map(summary).collect();
            let templates: Vec<_> = arr(project, "compositeCharacters")
                .iter()
                .map(summary)
                .collect();
            json!({"actors":actors,"templates":templates})
        }
        (None, None, Some(key)) => {
            let template = find(project, "compositeCharacters", &key)?;
            let layers: Vec<_> = arr(template, "objects").iter().map(|layer| {
                let animation_keys: Vec<_> = layer["animations"].as_object().into_iter().flat_map(|m| m.keys()).collect();
                json!({"id":layer["id"],"name":layer["name"],"alias":layer["alias"],"type":layer["type"],"parent_id":layer["parentId"],"animation_keys":animation_keys})
            }).collect();
            let validation = validate_template(template).err().map(|e| e.to_string());
            json!({"template":template["id"],"name":template["name"],"root":template["rootCompositeId"],"layers":layers,"valid":validation.is_none(),"validation_error":validation})
        }
        (Some(key), scene, None) => {
            let actor = find(project, "actors", &key)?;
            let models: Vec<_> = cast::models(actor).iter().map(|model| {
                let template = model["characterId"].as_str().and_then(|key| find(project,"compositeCharacters", key).ok());
                json!({"id":model["id"],"name":model["name"],"template":model["characterId"],"template_name":template.map(|t| &t["name"]),"template_available":template.is_some()})
            }).collect();
            let mut result = json!({"actor":key,"name":actor["name"],"models":models});
            if let Some(scene_key) = scene {
                let (ep, sc) = scene_position(project, &scene_key)?;
                let scene = &project["episodes"][ep]["scenes"][sc];
                result["scene"] = json!(scene_key);
                result["scene_revision"] = json!(version(scene));
                result["cast"] = cast_summary(scene, &key)?;
                if let Some(model) = model {
                    let args = json!({"op":"cast","scene":scene_key,"actor":key,"model":model,"part_map":part_map,"revision":project_revision(project),"scene_revision":version(scene)});
                    result["mapping"] = apply(&mut project.clone(), &args)?["mapping"].take();
                }
            }
            result
        }
        _ => bail!("指定人物及可选场景，或指定单独的模板"),
    };
    result["revision"] = json!(project_revision(project));
    Ok(result)
}

fn summary(v: &V) -> V {
    json!({"id":v["id"],"name":v["name"]})
}

fn find<'a>(project: &'a V, group: &str, key: &str) -> Result<&'a V> {
    let entries = &project[group];
    Ok(&entries[unique_index(entries, "id", key)?])
}

fn stage_actor<'a>(scene: &'a V, actor: &str) -> Result<Option<(usize, &'a V)>> {
    let mut matching = scene["setup"]["objects"]
        .as_array()
        .context("场景缺少图层")?
        .iter()
        .enumerate()
        .filter(|(_, value)| value["extraInfo"]["actorId"] == actor);
    let stage = matching.next();
    ensure!(
        matching.next().is_none(),
        "人物在此场景有多个上场实例，无法安全操作"
    );
    if let Some((_, object)) = stage {
        id(object)?;
    }
    Ok(stage)
}

fn cast_summary(scene: &V, actor: &str) -> Result<V> {
    Ok(stage_actor(scene, actor)?.map_or(V::Null, |(_, root)| json!({
        "object":root["id"],"model":root["extraInfo"]["modelId"],"visible":root["visible"] != false,"spawned":root["spawned"] != false,
        "legacy":root["extraInfo"]["kind"] != "actor_cast"
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Op {
    Cast,
    Hide,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Write {
    op: Op,
    scene: String,
    actor: String,
    model: Option<String>,
    #[serde(default)]
    part_map: HashMap<String, String>,
    revision: String,
    scene_revision: String,
}

pub(super) fn apply(project: &mut V, args: &V) -> Result<V> {
    let Write {
        op,
        scene,
        actor,
        model,
        revision,
        part_map,
        scene_revision,
    } = serde_json::from_value(args.clone())?;
    check_project_revision(project, &revision)?;
    let (ep, sc) = scene_position(project, &scene)?;
    let before = &project["episodes"][ep]["scenes"][sc];
    ensure!(
        scene_revision == version(before),
        "场景版本不匹配，请重新检查人物模型"
    );
    crate::editor::validate(before)?;
    let entry = find(project, "actors", &actor)?;
    let stage = stage_actor(before, &actor)?;
    let mut mapping = V::Null;
    let after = match op {
        Op::Hide => {
            ensure!(
                model.is_none() && part_map.is_empty(),
                "隐藏人物不能指定模型"
            );
            let (i, _) = stage.context("人物尚未在本场上场")?;
            let mut next = before.clone();
            next["setup"]["objects"][i]["visible"] = json!(false);
            next
        }
        Op::Cast => {
            let key = nonempty(model.as_deref().context("需要人物模型 ID")?)?;
            let mut variants = cast::models(entry)
                .into_iter()
                .filter(|model| model["id"] == key);
            let model = variants.next().context("人物未绑定该模型")?;
            ensure!(variants.next().is_none(), "人物模型 ID 重复");
            let template = find(project, "compositeCharacters", id_of_template(&model)?)?;
            validate_template(template)?;
            // Desktop cast_model reuses a direct child with matching modelId. Refuse
            // ambiguous or unrelated lookalikes rather than editing the wrong layer.
            if let Some((_, root)) = stage {
                let mut matches = arr(&before["setup"], "objects")
                    .iter()
                    .filter(|o| o["parentId"] == root["id"] && o["extraInfo"]["modelId"] == key);
                if let Some(child) = matches.next() {
                    ensure!(
                        matches.next().is_none()
                            && root["extraInfo"]["kind"] == "actor_cast"
                            && child["extraInfo"]["kind"] == "cast_model"
                            && child["extraInfo"]["characterId"] == template["id"],
                        "场景模型与当前绑定不一致，无法安全复用"
                    );
                }
            }
            let mut draft = Document::default();
            draft.p = json!({"actors":[entry],"compositeCharacters":[template],"episodes":[{"scenes":[before]}]});
            mapping = draft.cast_with_parts(&actor, key, &part_map)?;
            draft.p["episodes"][0]["scenes"][0].take()
        }
    };
    crate::editor::validate(&after)?;
    let mut result = json!({"scene":scene,"scene_revision":version(&after),"actor":actor,"cast":cast_summary(&after,&actor)?});
    if !mapping.is_null() {
        result["mapping"] = mapping;
    }
    project["episodes"][ep]["scenes"][sc] = after;
    result["revision"] = json!(project_revision(project));
    Ok(result)
}

fn id_of_template(model: &V) -> Result<&str> {
    nonempty(model["characterId"].as_str().context("模型未绑定模板")?)
}

fn validate_template(template: &V) -> Result<()> {
    use definitions::template_ids;
    let layers = &template["objects"];
    let ids = template_ids(layers)?;
    let layers = layers.as_array().unwrap();
    let root = nonempty(
        template["rootCompositeId"]
            .as_str()
            .context("模型缺少根图层 ID")?,
    )?;
    let by_id: HashMap<_, _> = layers
        .iter()
        .map(|o| (o["id"].as_str().unwrap(), o))
        .collect();
    let root_layer = by_id.get(root).context("模型缺少根图层")?;
    ensure!(
        root_layer["parentId"].is_null() || root_layer["parentId"] == "",
        "模型根图层不能有父级"
    );
    let mut children = HashMap::<&str, Vec<&str>>::new();
    for layer in layers {
        let key = id(layer)?;
        ensure!(layer["type"].is_string(), "模型图层缺少类型");
        if key != root {
            let parent = layer["parentId"].as_str().context("模型子层缺少父级")?;
            ensure!(
                by_id.get(parent).is_some_and(|p| p["type"] == "composite"),
                "模型子层父级不在模板或不是组合"
            );
            children.entry(parent).or_default().push(key);
        }
        if key != root {
            ensure!(
                layer["extraInfo"]["actorId"].is_null() || layer["extraInfo"]["actorId"] == "",
                "模型子层不得绑定其他场景人物"
            );
        }
        validate_links(layer, &ids)?;
    }
    let mut visited = 0;
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        visited += 1;
        pending.extend(children.remove(node).into_iter().flatten());
    }
    ensure!(visited == layers.len(), "模型图层层级断开或成环");
    Ok(())
}

// Use the same object-reference fields the desktop template exporter sanitizes.
fn validate_links(value: &V, ids: &HashSet<&str>) -> Result<()> {
    match value {
        V::Object(fields) => {
            for (key, value) in fields {
                match key.as_str() {
                    "parentId" | "targetObjectId" | "targetId" if !value.is_null() => {
                        let key = value.as_str().context("无效模型图层引用")?;
                        ensure!(
                            matches!(key, "" | "_self") || ids.contains(key),
                            "模型图层不能引用模板外对象"
                        );
                    }
                    "childIds" | "renderChain" | "targetIds" | "objectIds" | "memberIds"
                        if !value.is_null() =>
                    {
                        for target in value.as_array().context("无效的模型图层引用数组")?
                        {
                            ensure!(
                                target.as_str().is_some_and(|id| ids.contains(id)),
                                "模型图层不能引用模板外对象"
                            );
                        }
                    }
                    "inputs" if value.is_array() => {
                        for input in value.as_array().unwrap().iter().filter_map(V::as_str) {
                            if let Some(id) = input
                                .strip_prefix("@object:")
                                .or_else(|| input.strip_prefix("@post:"))
                            {
                                ensure!(ids.contains(id), "模型特效不能引用模板外对象");
                            }
                        }
                    }
                    _ => validate_links(value, ids)?,
                }
            }
        }
        V::Array(values) => {
            for value in values {
                validate_links(value, ids)?;
            }
        }
        _ => {}
    }
    Ok(())
}
