use super::*;
use crate::{project::cast, timeline::arr};
use serde::Deserialize;

const GROUPS: [(&str, &str); 4] = [
    ("backgrounds", "background"),
    ("props", "prop"),
    ("sounds", "sound"),
    ("musics", "music"),
];
const PAGE: usize = 12;

pub(crate) fn catalog(project: &V) -> V {
    json!({
        "assets":project["assets"],
        "actors":project["actors"],
        "compositeCharacters":project["compositeCharacters"],
        "sceneTemplates":project["sceneTemplates"]
    })
}

pub(crate) fn specs() -> [V; 3] {
    let string = json!({"type":"string","minLength":1});
    [
        tool(
            "search_project_assets",
            "Search the current project's registered assets, actors and models by exact ID, name or tags. Returns metadata and a catalog revision. Actor models include current scene state and template availability. Use next_offset with the same query for more results.",
            json!({"query":{"type":"string","maxLength":120},"kind":{"type":"string","enum":["actor","model","character_template","scene_template","background","prop","sound","music","video"]},"offset":{"type":"integer","minimum":0}}),
            &[],
        ),
        tool(
            "preview_cast",
            "Preview casting one or more existing project actors in this scene. Use exact actor and model IDs from search_project_assets and both revisions. Optional part_map maps old scene part IDs to destination template part IDs. Optional dialogue binds existing unassigned dialogue block IDs to the actor. Review warnings before apply_cast.",
            json!({"scene":string,"revision":string,"catalog_revision":string,
            "cast":{"type":"array","minItems":1,"maxItems":8,"items":{"type":"object",
                "additionalProperties":false,"required":["actor","model"],"properties":{
                    "actor":string,"model":string,"part_map":{"type":"object","additionalProperties":string},
                    "dialogue":{"type":"array","maxItems":32,"uniqueItems":true,"items":string}
                }}}}),
            &["scene", "revision", "catalog_revision", "cast"],
        ),
        tool(
            "apply_cast",
            "Submit the latest successful preview_cast candidate by exact preview_id, alone.",
            json!({"preview_id":string}),
            &["preview_id"],
        ),
    ]
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Search {
    #[serde(default)]
    query: String,
    kind: Option<String>,
    #[serde(default)]
    offset: usize,
}

pub(crate) fn search(catalog: &V, scene: &V, args: &V) -> Result<V> {
    let Search {
        query,
        kind,
        offset,
    } = serde_json::from_value(args.clone())?;
    ensure!(query.chars().count() <= 120, "检索词过长");
    ensure!(
        kind.as_deref().is_none_or(|k| matches!(
            k,
            "actor"
                | "model"
                | "character_template"
                | "scene_template"
                | "background"
                | "prop"
                | "sound"
                | "music"
                | "video"
        )),
        "未知素材类型"
    );
    let query = query.trim().to_lowercase();
    let words = query.split_whitespace().collect::<Vec<_>>();
    let mut matches = Vec::new();
    let mut add = |category: &str, item: &V, related: &[&V], metadata: V| {
        if kind.as_deref().is_some_and(|k| k != category) {
            return;
        }
        let Ok(key) = id(item) else { return };
        let fields = std::iter::once(item)
            .chain(related.iter().copied())
            .flat_map(|v| {
                [&v["id"], &v["name"], &v["title"]]
                    .into_iter()
                    .chain(arr(v, "tags"))
                    .filter_map(V::as_str)
            })
            .map(str::to_lowercase)
            .collect::<Vec<_>>();
        if !words
            .iter()
            .all(|word| fields.iter().any(|f| f.contains(*word)))
        {
            return;
        }
        let name = item["name"].as_str().or(item["title"].as_str());
        let rank = if !query.is_empty() && key.to_lowercase() == query {
            0
        } else if !query.is_empty() && name.is_some_and(|n| n.to_lowercase() == query) {
            1
        } else {
            2
        };
        let mut result = metadata;
        result["id"] = json!(key);
        result["kind"] = json!(category);
        result["name"] = json!(name.map(|n| n.chars().take(120).collect::<String>()));
        matches.push((rank, result));
    };

    let templates = arr(catalog, "compositeCharacters");
    let mut template_index = std::collections::HashMap::new();
    for t in templates {
        if let Ok(key) = id(t) {
            template_index
                .entry(key)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(t));
        }
    }
    let stage_objects = arr(&scene["setup"], "objects");
    let mut cast_objects = std::collections::HashMap::<&str, Vec<&V>>::new();
    for object in stage_objects {
        if let Some(actor) = object["extraInfo"]["actorId"].as_str() {
            cast_objects.entry(actor).or_default().push(object);
        }
    }
    for actor in arr(catalog, "actors") {
        let Ok(key) = id(actor) else { continue };
        let on_stage = cast_objects.get(key).map(Vec::as_slice).unwrap_or_default();
        let stage = match on_stage {
            [object] => json!({"object":object["id"],"model":object["extraInfo"]["modelId"],
                "visible":object["visible"] != false && object["spawned"] != false}),
            [] => V::Null,
            _ => json!({"ambiguous":true}),
        };
        let models = cast::models(actor);
        add(
            "actor",
            actor,
            &[],
            json!({"model_count":models.len(),"stage":stage}),
        );
        for model in &models {
            let template_id = model["characterId"].as_str();
            let template = template_id.and_then(|t| template_index.get(t).copied().flatten());
            let mut related = vec![actor];
            related.extend(template);
            add(
                "model",
                model,
                &related,
                json!({
                    "actor":key,"actor_name":actor["name"].as_str().map(|n| n.chars().take(120).collect::<String>()),
                    "template":template_id,"template_available":template.is_some(),"stage":stage
                }),
            );
        }
    }
    for (category, items) in [
        ("character_template", templates),
        ("scene_template", arr(catalog, "sceneTemplates")),
    ] {
        for item in items {
            add(category, item, &[], json!({}));
        }
    }
    for (group, category) in GROUPS {
        for item in arr(&catalog["assets"], group) {
            let category = if item["type"] == "video" {
                "video"
            } else {
                category
            };
            add(
                category,
                item,
                &[],
                json!({
                    "group":group,
                    "duration_ms":item["durationMs"].as_f64()
                }),
            );
        }
    }
    // Stable sorting preserves the project order within each match tier.
    matches.sort_by_key(|(rank, _)| *rank);
    let total = matches.len();
    let items = matches
        .into_iter()
        .skip(offset)
        .take(PAGE)
        .map(|(_, item)| item)
        .collect::<Vec<_>>();
    let end = offset.saturating_add(items.len());
    Ok(
        json!({"catalog_revision":version(catalog),"items":items,"total":total,
        "next_offset":(end < total).then_some(end)}),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CastRequest {
    scene: String,
    revision: String,
    catalog_revision: String,
    cast: Vec<Selection>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    actor: String,
    model: String,
    #[serde(default)]
    part_map: std::collections::HashMap<String, String>,
    #[serde(default)]
    dialogue: Vec<String>,
}

pub(crate) fn preview(catalog: &V, before: &V, args: &V) -> Result<(V, V)> {
    let request: CastRequest = serde_json::from_value(args.clone())?;
    ensure!(
        request.scene == id(before)? && request.revision == version(before),
        "场景或版本不匹配"
    );
    ensure!(
        request.catalog_revision == version(catalog),
        "素材目录已变更，请重新搜索"
    );
    ensure!(
        (1..=8).contains(&request.cast.len()),
        "每次选角需要 1–8 位人物"
    );
    let mut draft = json!({"actors":catalog["actors"],"compositeCharacters":catalog["compositeCharacters"],
        "episodes":[{"scenes":[before]}]});
    let mut actors = std::collections::HashSet::new();
    let mut blocks = std::collections::HashSet::new();
    let mut selected = Vec::new();
    for selection in &request.cast {
        ensure!(actors.insert(&selection.actor), "同次选角不能重复指定人物");
        ensure!(selection.dialogue.len() <= 32, "每位人物最多绑定 32 条对白");
        let result = cast_agent_model(
            &mut draft,
            &request.scene,
            &selection.actor,
            &selection.model,
            &json!(selection.part_map),
        )?;
        let instance = result["cast"]["object"]
            .as_str()
            .context("未生成舞台实例")?;
        let scene = &mut draft["episodes"][0]["scenes"][0];
        for key in &selection.dialogue {
            ensure!(blocks.insert(key), "同次选角不能重复指定对白");
            let block = scene["script"]
                .as_array_mut()
                .context("缺少剧本")?
                .iter_mut()
                .find(|b| b["id"] == key.as_str() && b["type"] == "dialogue")
                .context("指定对白不存在")?;
            let actor = block["actorId"].as_str().unwrap_or_default();
            let current = block["instanceId"].as_str().unwrap_or_default();
            ensure!(
                (actor.is_empty() || actor == selection.actor)
                    && (current.is_empty() || current == instance),
                "对白已绑定其他人物或实例"
            );
            cast::bind(block, &selection.actor, instance);
        }
        let warnings = arr(&result["mapping"], "warnings");
        selected.push(json!({"actor":selection.actor,"model":selection.model,"object":instance,
            "dialogue":selection.dialogue,"mapping_warnings":warnings.iter().take(8).collect::<Vec<_>>(),
            "mapping_warning_count":warnings.len()}));
    }
    let after = draft["episodes"][0]["scenes"][0].take();
    crate::editor::validate(&after)?;
    let quality = quality::check(
        &after,
        &json!({"scene":request.scene,"revision":version(&after)}),
    )?;
    let preview_id = version(&json!([
        request.catalog_revision,
        request.revision,
        version(&after)
    ]));
    Ok((
        json!({"scene":request.scene,"revision":request.revision,"cast":selected,"quality":quality,"preview_id":preview_id}),
        after,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixtures() -> (V, V) {
        let mut scene = blank("scene", "demo");
        scene["script"] = json!([{"id":"line","type":"dialogue","text":"你好","actions":[]}]);
        let project = json!({
            "assets":{"props":[{"id":"lantern","name":"纸灯","url":"private.png","tags":["道具"],"imageData":"secret"}]},
            "actors":[{"id":"hero","name":"林夏","characterId":"winter","voice":{"key":"secret"}},
                      {"id":"other","name":"小夏","models":[{"id":"missing","characterId":"none"}]}],
            "compositeCharacters":[{"id":"winter","name":"冬装","rootCompositeId":"r",
                "objects":[{"id":"r","type":"composite","parentId":null}]}]
        });
        (catalog(&project), scene)
    }

    #[test]
    fn search_is_bounded_ranked_and_metadata_only() -> Result<()> {
        let (mut catalog, scene) = fixtures();
        let asset = search(&catalog, &scene, &json!({"query":"道具"}))?;
        assert_eq!(asset["items"][0]["id"], "lantern");
        assert!(!asset.to_string().contains("private.png"));
        assert!(!asset.to_string().contains("secret"));
        let model = search(
            &catalog,
            &scene,
            &json!({"query":"林夏 冬装","kind":"model"}),
        )?;
        assert_eq!(model["items"][0]["id"], "winter");
        assert_eq!(model["items"][0]["template_available"], true);
        let missing = search(&catalog, &scene, &json!({"query":"missing","kind":"model"}))?;
        assert_eq!(missing["items"][0]["template_available"], false);
        catalog["assets"]["props"] = json!(
            (0..13)
                .map(|i| json!({"id":format!("p{i}"),"name":"纸灯"}))
                .collect::<Vec<_>>()
        );
        let first = search(&catalog, &scene, &json!({"query":"p12","kind":"prop"}))?;
        assert_eq!(first["items"][0]["id"], "p12");
        let first = search(&catalog, &scene, &json!({"kind":"prop"}))?;
        assert_eq!(first["next_offset"], 12);
        let last = search(
            &catalog,
            &scene,
            &json!({"kind":"prop","offset":first["next_offset"]}),
        )?;
        assert_eq!(last["items"][0]["id"], "p12");
        assert!(last["next_offset"].is_null());
        Ok(())
    }

    #[test]
    fn cast_preserves_instance_and_rejects_stale_scope_or_unbound_model() -> Result<()> {
        let (catalog, scene) = fixtures();
        let args = json!({"scene":"scene","revision":version(&scene),"catalog_revision":version(&catalog),
            "cast":[{"actor":"hero","model":"winter","dialogue":["line"]}]});
        for (key, value) in [
            ("scene", "other"),
            ("revision", "stale"),
            ("catalog_revision", "stale"),
        ] {
            let mut invalid = args.clone();
            invalid[key] = json!(value);
            assert!(preview(&catalog, &scene, &invalid).is_err());
        }
        let mut invalid = args.clone();
        invalid["cast"][0]["model"] = json!("invented");
        assert!(preview(&catalog, &scene, &invalid).is_err());
        let (summary, after) = preview(&catalog, &scene, &args)?;
        let instance = &summary["cast"][0]["object"];
        assert_eq!(after["script"][0]["instanceId"], *instance);
        assert_eq!(after["script"][0]["actorId"], "hero");
        assert!(scene["script"][0]["instanceId"].is_null());
        let mut again = args;
        again["revision"] = json!(version(&after));
        let (_, same) = preview(&catalog, &after, &again)?;
        assert_eq!(after, same);
        Ok(())
    }
}
