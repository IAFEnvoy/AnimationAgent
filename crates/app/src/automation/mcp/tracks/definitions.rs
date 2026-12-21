use super::*;
use std::collections::HashSet;

#[derive(Deserialize)]
#[serde(tag = "scope", rename_all = "snake_case", deny_unknown_fields)]
enum Target {
    Scene {
        scene: String,
        object: String,
        animation: Option<String>,
    },
    Asset {
        kind: AssetKind,
        asset: String,
        animation: Option<String>,
    },
    CharacterTemplate {
        template: String,
        object: String,
        animation: Option<String>,
    },
    Preset {
        preset: Option<String>,
        target_key: Option<String>,
    },
    SystemPreset {
        preset: Option<String>,
    },
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum AssetKind {
    Background,
    Prop,
    Sound,
    Music,
    Expression,
    LegacyBackground,
}

impl AssetKind {
    fn address<'a>(self, key: &'a str, project: &V) -> Result<AssetAddress<'a>> {
        nonempty(key)?;
        let field = match self {
            Self::Background => "backgrounds",
            Self::Prop => "props",
            Self::Sound => "sounds",
            Self::Music => "musics",
            Self::Expression => return AssetAddress::map(project, "expressions", key),
            Self::LegacyBackground => return AssetAddress::map(project, "backgrounds", key),
        };
        Ok(AssetAddress::List {
            field,
            index: unique_index(&project["assets"][field], "id", key)?,
        })
    }
}

enum AssetAddress<'a> {
    List { field: &'static str, index: usize },
    Map { field: &'static str, key: &'a str },
}

impl<'a> AssetAddress<'a> {
    fn map(project: &V, field: &'static str, key: &'a str) -> Result<Self> {
        project[field]
            .get(key)
            .filter(|v| v.is_object())
            .context("找不到素材")?;
        Ok(Self::Map { field, key })
    }
    fn get<'p>(&self, project: &'p V) -> &'p V {
        match *self {
            Self::List { field, index } => &project["assets"][field][index],
            Self::Map { field, key } => &project[field][key],
        }
    }
    fn get_mut<'p>(&self, project: &'p mut V) -> &'p mut V {
        // Address is resolved by exact ID and checked on this same project, before mutation.
        match *self {
            Self::List { field, index } => &mut project["assets"][field][index],
            Self::Map { field, key } => &mut project[field][key],
        }
    }
}

fn target_schema(edit: bool) -> V {
    let string = string_schema();
    let variant = |scope: &str, fields: V, required: &[&str]| {
        let mut fields = fields;
        fields["scope"] = json!({"const":scope});
        let mut required = required.to_vec();
        required.push("scope");
        json!({"type":"object","properties":fields,"required":required,"additionalProperties":false})
    };
    let mut choices = vec![
        variant(
            "asset",
            json!({"kind":{"type":"string","enum":["background","prop","sound","music","expression","legacy_background"]},"asset":string,"animation":string}),
            if edit {
                &["kind", "asset", "animation"]
            } else {
                &["kind", "asset"]
            },
        ),
        variant(
            "character_template",
            json!({"template":string,"object":string,"animation":string}),
            if edit {
                &["template", "object", "animation"]
            } else {
                &["template", "object"]
            },
        ),
        variant(
            "preset",
            if edit {
                json!({"preset":string,"target_key":string})
            } else {
                json!({"preset":string})
            },
            if edit { &["preset", "target_key"] } else { &[] },
        ),
    ];
    if !edit {
        choices.push(variant("system_preset", json!({"preset":string}), &[]));
        choices.push(variant(
            "scene",
            json!({"scene":string,"object":string,"animation":string}),
            &["scene", "object"],
        ));
    }
    json!({"oneOf":choices})
}

pub(super) fn inspect_spec() -> V {
    tool(
        "inspect_animation",
        "Inspect animation definitions, not sampled frames. Select target.scope: scene (scene/object; local and inherited asset definitions shown separately), asset (kind/asset), character_template (template/object), preset (custom), or system_preset (read-only); omit preset for IDs and names. Omit animation to list definitions; use its exact map key to inspect one. Returns revision for shared writes and scene_revision for local writes.",
        json!({"target":target_schema(false)}),
        &["target"],
    )
}

pub(super) fn edit_spec() -> V {
    tool(
        "apply_shared_track_edits",
        &format!(
            "Atomically edit ONE existing asset or character-template animation, or ONE target group of a custom preset. Use revision from inspect_animation. Preset target_key is a targetTracks[].targetKey. This changes the shared definition (including live asset users), not scene-local definitions or already-copied templates/presets. Shared edits only touch non-XFL transform/visibility tracks; asset tracks must be self-targeted.{EDIT_HELP}"
        ),
        json!({"target":target_schema(true),"revision":string_schema(),"edits":edit_schema()}),
        &["target", "revision", "edits"],
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Inspection {
    target: Target,
}

fn animation_map(owner: &V, animation: Option<&str>) -> Result<V> {
    let map = &owner["animations"];
    if map.is_null() {
        return Ok(json!({}));
    }
    let map = map.as_object().context("动画定义必须为对象映射")?;
    Ok(match animation {
        Some(key) => map
            .get(key)
            .map_or_else(|| json!({}), |def| json!({ (key):def })),
        None => json!(map),
    })
}

pub(super) fn inspect(project: &V, args: &V) -> Result<V> {
    let Inspection { target } = serde_json::from_value(args.clone())?;
    let mut result = match target {
        Target::Scene {
            scene,
            object,
            animation,
        } => {
            let (e, s) = scene_position(project, &scene)?;
            let scene = &project["episodes"][e]["scenes"][s];
            let objects = &scene["setup"]["objects"];
            let owner = &objects[unique_index(objects, "id", &object)?];
            let asset = crate::timeline::asset(project, owner);
            let asset_target = scene_asset_target(project, owner, asset);
            let key = animation.as_deref().map(nonempty).transpose()?;
            let local = animation_map(owner, key)?;
            let inherited = animation_map(asset, key)?;
            ensure!(
                key.is_none()
                    || local.as_object().is_some_and(|v| !v.is_empty())
                    || inherited.as_object().is_some_and(|v| !v.is_empty()),
                "找不到指定动画键"
            );
            json!({"scope":"scene","scene":scene["id"],"scene_revision":version(scene),"object":object,
                "definitions":local,"asset_definitions":inherited,"asset_target":asset_target,"initial_animations":owner["initialAnimations"]})
        }
        Target::Asset {
            kind,
            asset,
            animation,
        } => {
            let owner = kind.address(&asset, project)?.get(project);
            inspect_owner("asset", &asset, owner, animation.as_deref())?
        }
        Target::CharacterTemplate {
            template,
            object,
            animation,
        } => {
            let models = &project["compositeCharacters"];
            let layers = &models[unique_index(models, "id", &template)?]["objects"];
            let owner = &layers[unique_index(layers, "id", &object)?];
            let mut result =
                inspect_owner("character_template", &object, owner, animation.as_deref())?;
            result["template"] = json!(template);
            result
        }
        Target::Preset { preset, target_key } => {
            ensure!(target_key.is_none(), "检查预设不需要 target_key");
            let presets = &project["customPresetAnimations"];
            let presets = if presets.is_null() {
                &[][..]
            } else {
                presets.as_array().context("工程预设不是数组")?.as_slice()
            };
            inspect_presets("preset", presets, preset.as_deref())?
        }
        Target::SystemPreset { preset } => inspect_presets(
            "system_preset",
            crate::motion::system_presets(),
            preset.as_deref(),
        )?,
    };
    result["revision"] = json!(project_revision(project));
    Ok(result)
}

fn scene_asset_target(project: &V, owner: &V, asset: &V) -> Option<V> {
    let key = owner["refId"].as_str().filter(|id| !id.is_empty())?;
    if !asset.is_object() {
        return None;
    }
    // Identify the same storage that timeline::asset actually resolved; a legacy
    // background can be inherited even by a non-background instance.
    let kind = match owner["type"].as_str() {
        Some("expression") => "expression",
        _ if std::ptr::eq(asset, &project["backgrounds"][key]) => "legacy_background",
        Some("background") => "background",
        Some("audio") => "sound",
        _ => "prop",
    };
    Some(json!({"scope":"asset","kind":kind,"asset":key}))
}

fn inspect_presets(scope: &str, presets: &[V], key: Option<&str>) -> Result<V> {
    if let Some(key) = key {
        let mut matches = presets.iter().filter(|preset| preset["id"] == key);
        nonempty(key)?;
        let definition = matches.next().context("找不到预设")?;
        ensure!(matches.next().is_none(), "预设标识重复");
        Ok(json!({"scope":scope,"definition":definition}))
    } else {
        let entries: Vec<_> = presets
            .iter()
            .map(|p| json!({"id":p["id"],"name":p["name"]}))
            .collect();
        Ok(json!({"scope":scope,"presets":entries}))
    }
}

fn inspect_owner(scope: &str, id: &str, owner: &V, animation: Option<&str>) -> Result<V> {
    let definitions = animation_map(owner, animation.map(nonempty).transpose()?)?;
    if let Some(key) = animation {
        ensure!(definitions.get(key).is_some(), "找不到指定动画键");
    }
    Ok(
        json!({"scope":scope,"id":id,"definitions":definitions,"initial_animations":owner["initialAnimations"]}),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Write {
    target: Target,
    revision: String,
    edits: V,
}

pub(super) fn apply(project: &mut V, args: &V) -> Result<V> {
    let Write {
        target,
        revision,
        edits,
    } = serde_json::from_value(args.clone())?;
    check_project_revision(project, &revision)?;
    let edits = parse_edits(&edits)?;
    // Resolve the destination once and replace only the selected definition/group
    // after every edit is validated on a detached clone.
    let mut result = match target {
        Target::Asset {
            kind,
            asset,
            animation,
        } => {
            let key = animation_key(animation.as_deref())?;
            let address = kind.address(&asset, project)?;
            let next = edited_definition(address.get(project), key, edits, None)?;
            address.get_mut(project)["animations"][key] = next.clone();
            json!({"scope":"asset","asset":asset,"animation":key,"definition":next})
        }
        Target::CharacterTemplate {
            template,
            object,
            animation,
        } => {
            let key = animation_key(animation.as_deref())?;
            let models = &project["compositeCharacters"];
            let model = unique_index(models, "id", &template)?;
            let layers = &models[model]["objects"];
            let layer = unique_index(layers, "id", &object)?;
            let template_ids = template_ids(layers)?;
            let next = edited_definition(&layers[layer], key, edits, Some(&template_ids))?;
            project["compositeCharacters"][model]["objects"][layer]["animations"][key] =
                next.clone();
            json!({"scope":"character_template","template":template,"object":object,"animation":key,"definition":next})
        }
        Target::Preset { preset, target_key } => {
            let key = nonempty(preset.as_deref().context("需要工程预设 ID")?)?;
            let target_key = nonempty(target_key.as_deref().context("需要预设轨道目标键")?)?;
            let presets = &project["customPresetAnimations"];
            let index = unique_index(presets, "id", key)?;
            let preset = &presets[index];
            ensure!(preset["origin"] != "system", "系统预设为只读");
            unique_index(&preset["expectedTargets"], "key", target_key)?;
            let group = unique_index(&preset["targetTracks"], "targetKey", target_key)?;
            let mut tracks = preset["targetTracks"][group]["tracks"].clone();
            validate_targets(&tracks, None)?;
            apply_edits(&mut tracks, edits, TrackScope::PresetGroup)?;
            project["customPresetAnimations"][index]["targetTracks"][group]["tracks"] =
                tracks.clone();
            json!({"scope":"preset","preset":key,"target_key":target_key,"tracks":tracks})
        }
        Target::SystemPreset { .. } => bail!("系统预设为只读"),
        Target::Scene { .. } => bail!("场景本地定义只能通过 apply_track_edits 编辑"),
    };
    result["revision"] = json!(project_revision(project));
    Ok(result)
}

fn animation_key(key: Option<&str>) -> Result<&str> {
    nonempty(key.context("需要动画映射键")?)
}

fn edited_definition(
    owner: &V,
    key: &str,
    edits: Vec<Edit>,
    allowed_ids: Option<&HashSet<&str>>,
) -> Result<V> {
    let mut def = owner["animations"]
        .as_object()
        .and_then(|m| m.get(key))
        .cloned()
        .context("找不到指定动画键")?;
    ensure!(
        def["aaClock"].is_null() && def["aaXfl"] != true,
        "不能编辑 XFL 动画定义"
    );
    validate_targets(&def["tracks"], allowed_ids)?;
    apply_edits(
        def.get_mut("tracks").context("缺少动画轨道数组")?,
        edits,
        TrackScope::Shared,
    )?;
    Ok(def)
}

pub(super) fn template_ids(layers: &V) -> Result<HashSet<&str>> {
    let mut ids = HashSet::new();
    for layer in layers.as_array().context("模板缺少图层数组")? {
        let key = nonempty(id(layer)?)?;
        ensure!(key != "_self" && ids.insert(key), "模板图层 ID 重复或保留");
    }
    Ok(ids)
}

pub(super) fn validate_targets(tracks: &V, allowed_ids: Option<&HashSet<&str>>) -> Result<()> {
    for track in tracks.as_array().context("缺少动画轨道数组")? {
        ensure!(track.is_object(), "轨道不是对象");
        if !track["targetObjectId"].is_null() {
            let target = track["targetObjectId"].as_str().context("无效的轨道目标")?;
            ensure!(
                matches!(target, "" | "_self")
                    || allowed_ids.is_some_and(|ids| ids.contains(target)),
                "共享动画不能引用模板外或场景对象: {target}"
            );
        }
    }
    Ok(())
}
