//! Pure preview planning for screenplay-to-project import.

use super::mapping;
use super::mapping::{
    BlockMapping, DocumentMapping, SceneMapping, ScreenplayMapping, hash_text, importable,
    project_block_hash, project_block_type, scene_source_fingerprint, source_block_hash,
    write_mapping,
};
use super::*;
use crate::editor::{self, uid};
use crate::timeline::{arr, n};
use anyhow::{Result, ensure};
use screenplay_core::{
    BlockKind, Episode as SourceEpisode, Scene as SourceScene, SceneStatus, ScriptBlock,
};
use serde_json::{Value as V, json};
use std::collections::{BTreeMap, BTreeSet};

const TTS_KEYS: [&str; 9] = [
    "audioPath",
    "aaLipKeys",
    "duration",
    "aaLipThreshold",
    "aaLipHold",
    "aaPerformance",
    "voiceId",
    "aaApiModel",
    "aaLocalModel",
];

#[derive(Clone, Debug)]
struct ActorResolution {
    actor: Option<String>,
    missing: bool,
}

struct ActorSetup {
    resolutions: BTreeMap<String, ActorResolution>,
    previews: Vec<ActorPreview>,
    characters: BTreeMap<String, String>,
}

struct EpisodeContext {
    target: EpisodeTarget,
    target_editable: bool,
    project_episode_id: Option<String>,
    label: String,
    issue: Option<String>,
}

struct ScenePlanData {
    status: ScenePrecheck,
    project_scene_id: Option<String>,
    project_episode_id: Option<String>,
    added_blocks: usize,
    updated_blocks: usize,
    unchanged_blocks: usize,
    removed_blocks: usize,
    visual_notes: usize,
    mapping_changed: bool,
    mapping: Option<SceneMapping>,
    scene: Option<V>,
    changes: Vec<ChangePreview>,
    issues: Vec<ImportIssue>,
}

impl ScenePlanData {
    fn blocked(
        project_scene_id: Option<String>,
        project_episode_id: Option<String>,
        visual_notes: usize,
    ) -> Self {
        Self {
            status: ScenePrecheck::Conflict,
            project_scene_id,
            project_episode_id,
            added_blocks: 0,
            updated_blocks: 0,
            unchanged_blocks: 0,
            removed_blocks: 0,
            visual_notes,
            mapping_changed: false,
            mapping: None,
            scene: None,
            changes: Vec::new(),
            issues: Vec::new(),
        }
    }
}

pub(crate) fn prepare(
    project: &ProjectSnapshot,
    source: &LoadedSource,
    options: &ImportOptions,
) -> Result<PreparedImport> {
    let old_mapping = mapping::read_mapping(&project.project)?;
    let doc_id = source.document_id().to_owned();
    let old_doc = old_mapping
        .documents
        .get(&doc_id)
        .cloned()
        .unwrap_or_default();
    let mut new_doc = old_doc.clone();
    let mut candidate = project.project.clone();
    let mut issues = Vec::new();
    let mut changes = Vec::new();

    let used_characters = used_characters(source, options);
    let actor_setup = resolve_actors(project, source, options, &used_characters, &old_doc);
    new_doc.characters = actor_setup.characters;
    let actors = actor_setup.previews;

    let accepted_source: BTreeSet<String> = source
        .document
        .scenes
        .iter()
        .filter(|scene| is_current_accept(scene))
        .map(|scene| scene.id.clone())
        .collect();
    let leftover_mapped_scenes = old_doc
        .scenes
        .keys()
        .filter(|id| !accepted_source.contains(*id))
        .count();
    if leftover_mapped_scenes > 0 {
        issues.push(ImportIssue {
            severity: IssueSeverity::Info,
            category: "工程保留",
            source_scene_id: None,
            project_scene_id: None,
            block_key: None,
            summary: format!(
                "工程保留 {leftover_mapped_scenes} 个当前来源不可导入的已映射场次"
            ),
            detail: "来源已删除、未采纳或已过期的场次不会删除工程场景。".into(),
        });
    }

    let mut scene_previews = Vec::new();
    let mut episode_previews = Vec::new();
    let mut focus_scene_id = None;

    for source_episode in &source.document.script.script.episodes {
        let selected_accepted = episode_scenes(source, source_episode, options)
            .into_iter()
            .filter(|scene| is_current_accept(scene))
            .collect::<Vec<_>>();
        let selected_accepted_count = selected_accepted.len();
        let new_candidates = selected_accepted
            .iter()
            .filter(|scene| !old_doc.scenes.contains_key(&scene.id))
            .filter(|scene| scene_has_importable(scene))
            .count();
        let actionable = selected_accepted.iter().any(|scene| {
            old_doc.scenes.contains_key(&scene.id) || scene_has_importable(scene)
        });
        let context = resolve_episode_context(
            project,
            source,
            source_episode,
            &old_doc,
            options,
            &mut candidate,
            new_candidates,
        )?;

        if selected_accepted_count > 0 && actionable {
            if let Some(project_episode_id) = &context.project_episode_id {
                let mut mapping = old_doc
                    .episodes
                    .get(&source_episode.id)
                    .cloned()
                    .unwrap_or_default();
                mapping.project_episode_id = project_episode_id.clone();
                new_doc.episodes.insert(source_episode.id.clone(), mapping);
            }
        }
        if let Some(issue) = &context.issue {
            issues.push(ImportIssue {
                severity: IssueSeverity::Warning,
                category: "分集映射",
                source_scene_id: None,
                project_scene_id: context.project_episode_id.clone(),
                block_key: None,
                summary: issue.clone(),
                detail: format!(
                    "来源分集「{}」的目标分集为「{}」。",
                    source_episode.title, context.label
                ),
            });
        }
        episode_previews.push(EpisodePreview {
            source_episode_id: source_episode.id.clone(),
            title: source_episode.title.clone(),
            target: context.target.clone(),
            target_editable: context.target_editable,
            target_label: context.label.clone(),
            issue: context.issue.clone(),
        });

        for summary in &source_episode.scenes {
            let Some(scene) = source.document.scene(&summary.id) else {
                continue;
            };
            let selectable = is_current_accept(scene);
            let selected = selectable && options.selected.contains(&scene.id);
            let visual_notes = accepted_visual_notes(scene);
            let mut preview = ScenePreview {
                source_episode_id: source_episode.id.clone(),
                source_scene_id: scene.id.clone(),
                title: scene.title.clone(),
                order: scene.order,
                selectable,
                selected,
                status: if selected {
                    ScenePrecheck::Unchanged
                } else if selectable {
                    ScenePrecheck::NotSelected
                } else {
                    ScenePrecheck::Skip
                },
                skip_reason: None,
                project_scene_id: old_doc
                    .scenes
                    .get(&scene.id)
                    .map(|mapping| mapping.project_scene_id.clone()),
                added_blocks: 0,
                updated_blocks: 0,
                unchanged_blocks: 0,
                removed_blocks: 0,
                visual_notes,
                mapping_changed: false,
            };
            if !selectable {
                preview.status = ScenePrecheck::Skip;
                preview.skip_reason = Some(skip_reason(scene).into());
                scene_previews.push(preview);
                continue;
            }
            if !selected {
                preview.skip_reason = Some("未选择".into());
                scene_previews.push(preview);
                continue;
            }

            let data = if let Some(old_scene) = old_doc.scenes.get(&scene.id) {
                plan_existing_scene(
                    scene,
                    old_scene,
                    &project.project,
                    &actor_setup.resolutions,
                )?
            } else {
                plan_new_scene(scene, &context, &actor_setup.resolutions)?
            };
            preview.project_scene_id = data.project_scene_id.clone();
            preview.status = data.status;
            preview.added_blocks = data.added_blocks;
            preview.updated_blocks = data.updated_blocks;
            preview.unchanged_blocks = data.unchanged_blocks;
            preview.removed_blocks = data.removed_blocks;
            preview.visual_notes = data.visual_notes;
            preview.mapping_changed = data.mapping_changed;
            if data.status == ScenePrecheck::Skip {
                preview.skip_reason = Some(if data.added_blocks == 0
                    && data.updated_blocks == 0
                    && data.unchanged_blocks == 0
                    && data.removed_blocks == 0
                {
                    "没有可导入的对白或旁白".into()
                } else {
                    "没有需要写入的内容".into()
                });
            }
            if side_effects_visible(&data) {
                focus_scene_id.get_or_insert_with(|| {
                    data.project_scene_id
                        .clone()
                        .unwrap_or_else(|| scene.id.clone())
                });
            }
            if let Some(mapping) = data.mapping {
                new_doc.scenes.insert(scene.id.clone(), mapping);
            }
            if let Some(updated) = data.scene {
                if let Some(project_scene_id) = &data.project_scene_id {
                    if let Some(current) = old_doc.scenes.get(&scene.id)
                        && current.project_scene_id == *project_scene_id
                    {
                        replace_scene(&mut candidate, project_scene_id, updated);
                    } else if data.status == ScenePrecheck::New {
                        let target = data
                            .project_episode_id
                            .as_deref()
                            .or(context.project_episode_id.as_deref());
                        if let Some(target) = target {
                            append_scene(&mut candidate, target, updated);
                        }
                    }
                }
            }
            issues.extend(data.issues);
            changes.extend(data.changes);
            scene_previews.push(preview);
        }
    }

    let accepted_scenes = source.accepted_scene_count();
    let selected_scenes = scene_previews
        .iter()
        .filter(|scene| scene.selected && scene.selectable)
        .count();
    let new_scenes = scene_previews
        .iter()
        .filter(|scene| scene.selected && scene.status == ScenePrecheck::New)
        .count();
    let updated_scenes = scene_previews
        .iter()
        .filter(|scene| scene.selected && scene.status == ScenePrecheck::Update)
        .count();
    let unchanged_scenes = scene_previews
        .iter()
        .filter(|scene| scene.selected && scene.status == ScenePrecheck::Unchanged)
        .count();
    let skipped_scenes = scene_previews
        .iter()
        .filter(|scene| scene.selected && scene.status == ScenePrecheck::Skip)
        .count();
    let conflict_scenes = scene_previews
        .iter()
        .filter(|scene| scene.selected && scene.status == ScenePrecheck::Conflict)
        .count();
    let actionable_selected = scene_previews.iter().any(|scene| {
        scene.selected
            && matches!(
                scene.status,
                ScenePrecheck::New
                    | ScenePrecheck::Update
                    | ScenePrecheck::Unchanged
                    | ScenePrecheck::Conflict
            )
    });

    let actor_changes = map_changes(&old_doc.characters, &new_doc.characters);
    let episode_changes = map_changes(&old_doc.episodes, &new_doc.episodes);
    let scene_changes = map_changes(&old_doc.scenes, &new_doc.scenes);
    let mapping_changes = actor_changes + episode_changes + scene_changes;
    if new_doc != old_doc {
        let mut mapping: ScreenplayMapping = old_mapping;
        mapping.documents.insert(doc_id.clone(), new_doc);
        write_mapping(&mut candidate, &mapping)?;
    }

    let can_apply = selected_scenes > 0
        && conflict_scenes == 0
        && actionable_selected
        && (new_scenes + updated_scenes > 0 || mapping_changes > 0);

    Ok(PreparedImport {
        source_path: source.path.clone(),
        source_file_hash: source.file_hash.clone(),
        source_title: source.title().to_owned(),
        project_path: project.path.clone(),
        project_name: project.name.clone(),
        project_hash: project.current_hash.clone(),
        project_base_hash: project.base_hash.clone(),
        candidate,
        episodes: episode_previews,
        scenes: scene_previews,
        actors,
        changes,
        issues,
        accepted_scenes,
        selected_scenes,
        new_scenes,
        updated_scenes,
        unchanged_scenes,
        skipped_scenes,
        conflict_scenes,
        mapping_changes,
        focus_scene_id,
        can_apply,
    })
}

fn side_effects_visible(data: &ScenePlanData) -> bool {
    matches!(data.status, ScenePrecheck::New | ScenePrecheck::Update) || data.mapping_changed
}

fn episode_scenes<'a>(
    source: &'a LoadedSource,
    episode: &'a SourceEpisode,
    options: &ImportOptions,
) -> Vec<&'a SourceScene> {
    episode
        .scenes
        .iter()
        .filter(|summary| options.selected.contains(&summary.id))
        .filter_map(|summary| source.document.scene(&summary.id))
        .collect()
}

fn used_characters(source: &LoadedSource, options: &ImportOptions) -> BTreeSet<String> {
    let mut used = BTreeSet::new();
    for id in &options.selected {
        let Some(scene) = source.document.scene(id) else {
            continue;
        };
        if !is_current_accept(scene) {
            continue;
        }
        let Some(accepted) = scene.accepted.as_ref() else {
            continue;
        };
        for block in accepted.blocks.iter().filter(|block| importable(block)) {
            if block.kind == BlockKind::Dialogue
                && let Some(speaker) = &block.speaker
            {
                used.insert(speaker.clone());
            }
        }
    }
    used
}

fn resolve_actors(
    project: &ProjectSnapshot,
    source: &LoadedSource,
    options: &ImportOptions,
    used: &BTreeSet<String>,
    old: &DocumentMapping,
) -> ActorSetup {
    let actors = project_actors(&project.project);
    let mut resolutions = BTreeMap::new();
    let mut previews = Vec::new();
    let mut characters = old.characters.clone();
    for character in &source.document.entities.characters {
        let current = old.characters.get(&character.id).cloned();
        let choice = options
            .actors
            .get(&character.id)
            .cloned()
            .unwrap_or_else(|| current.clone());
        let target = choice
            .as_ref()
            .and_then(|actor| actors.iter().find(|(id, _)| id == actor).cloned());
        let missing = choice.is_some() && target.is_none();
        let resolved = target.as_ref().map(|(id, _)| id.clone());
        if target.is_some() {
            characters.insert(character.id.clone(), resolved.clone().unwrap_or_default());
        } else if choice.is_none() {
            characters.remove(&character.id);
        }
        let used_here = used.contains(&character.id);
        let same_name = actors
            .iter()
            .filter(|(id, actor)| {
                actor["name"].as_str() == Some(character.name.as_str()) && choice.as_deref() != Some(id)
            })
            .map(|(id, actor)| {
                format!(
                    "{}（{}）",
                    actor["name"].as_str().unwrap_or(id),
                    id
                )
            })
            .collect::<Vec<_>>();
        let (models, voice) = target.as_ref().map_or_else(
            || (Vec::new(), "—".to_owned()),
            |(_, actor)| (actor_models(actor), voice_label(actor)),
        );
        let issue = if used_here && missing {
            Some("已确认映射的工程人物不存在，请重新选择".into())
        } else if used_here && choice.is_none() {
            Some("未选角：对白将不绑定工程人物".into())
        } else if missing {
            Some("已确认映射的工程人物不存在（本批未使用）".into())
        } else {
            None
        };
        resolutions.insert(
            character.id.clone(),
            ActorResolution {
                actor: resolved,
                missing,
            },
        );
        previews.push(ActorPreview {
            source_character_id: character.id.clone(),
            source_name: character.name.clone(),
            project_actor_id: if target.is_some() || missing {
                choice
            } else {
                None
            },
            models,
            voice,
            missing,
            same_name,
            used: used_here,
            issue,
        });
    }
    ActorSetup {
        resolutions,
        previews,
        characters,
    }
}

fn project_actors(project: &V) -> Vec<(String, V)> {
    arr(project, "actors")
        .iter()
        .filter_map(|actor| {
            let id = actor["id"].as_str()?.to_owned();
            Some((id, actor.clone()))
        })
        .collect()
}

fn actor_models(actor: &V) -> Vec<String> {
    crate::project::cast::models(actor)
        .into_iter()
        .enumerate()
        .map(|(index, model)| {
            model["name"]
                .as_str()
                .filter(|name| !name.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("模型 {}", index + 1))
        })
        .collect()
}

fn voice_label(actor: &V) -> String {
    let voice = &actor["voice"];
    let Some(object) = voice.as_object() else {
        return "未绑定音色".into();
    };
    if object.is_empty() {
        return "使用服务默认音色".into();
    }
    if let Some(service) = voice["aaService"].as_str() {
        if let Some(name) = voice["aaVoice"].as_str().filter(|name| !name.is_empty()) {
            return format!("已绑定：{service} / {name}");
        }
        return format!("已绑定服务：{service}");
    }
    if let Some(id) = voice["voiceId"].as_str().filter(|id| !id.is_empty()) {
        return format!("已绑定音色：{id}");
    }
    if let Some(speaker) = voice["aaSpeaker"].as_u64() {
        return format!("已绑定本地音色：{speaker}");
    }
    "已绑定音色".into()
}

fn resolve_episode_context(
    project: &ProjectSnapshot,
    source: &LoadedSource,
    episode: &SourceEpisode,
    old: &DocumentMapping,
    options: &ImportOptions,
    candidate: &mut V,
    new_candidates: usize,
) -> Result<EpisodeContext> {
    let mapped_raw = old
        .episodes
        .get(&episode.id)
        .map(|mapping| mapping.project_episode_id.clone());
    let mapped = mapped_raw
        .as_ref()
        .filter(|id| project_episode(&project.project, id).is_some())
        .cloned();
    let inferred = episode
        .scenes
        .iter()
        .filter_map(|summary| source.document.scene(&summary.id))
        .filter(|scene| is_current_accept(scene))
        .find_map(|scene| {
            let mapping = old.scenes.get(&scene.id)?;
            let (episode_id, _, _) = project_scene_location(&project.project, &mapping.project_scene_id)?;
            Some(episode_id)
        });
    let mut issue = None;
    let (target, target_editable) = if let Some(episode_id) = inferred {
        if let Some(raw) = &mapped_raw
            && raw != &episode_id
        {
            issue = Some("分集映射与现有场景所在分集不一致，已按现有场景重新定位".into());
        } else if mapped_raw.is_some() && mapped.is_none() {
            issue = Some("原分集映射已丢失，已按现有场景重新定位".into());
        }
        (EpisodeTarget::Existing(episode_id), false)
    } else if let Some(episode_id) = mapped {
        (EpisodeTarget::Existing(episode_id), false)
    } else {
        if mapped_raw.is_some() {
            issue = Some("原分集映射已丢失，请重新选择目标分集".into());
        }
        (
            options.episodes.get(&episode.id).cloned().unwrap_or(EpisodeTarget::New),
            true,
        )
    };
    let mut project_episode_id = match &target {
        EpisodeTarget::Existing(id) => project_episode(&project.project, id).map(|_| id.clone()),
        EpisodeTarget::New => None,
    };
    if matches!(target, EpisodeTarget::Existing(_)) && project_episode_id.is_none() {
        issue = Some("目标工程分集不存在，请重新选择".into());
    }
    if new_candidates > 0 && target == EpisodeTarget::New {
        let id = create_project_episode(candidate, episode)?;
        project_episode_id = Some(id);
    }
    let label = match &target {
        EpisodeTarget::New => "新建分集".into(),
        EpisodeTarget::Existing(id) => project_episode(&project.project, id)
            .map(|episode| project_episode_label(episode))
            .unwrap_or_else(|| "目标分集不存在".into()),
    };
    Ok(EpisodeContext {
        target,
        target_editable,
        project_episode_id,
        label,
        issue,
    })
}

fn project_episode_label(episode: &V) -> String {
    let name = episode["name"].as_str().unwrap_or_default();
    let number = episode["episodeNumber"].as_u64().unwrap_or(0);
    if name.is_empty() {
        format!("第 {number} 集")
    } else {
        format!("第 {number} 集 · {name}")
    }
}

fn create_project_episode(project: &mut V, source: &SourceEpisode) -> Result<String> {
    let number = arr(project, "episodes")
        .iter()
        .map(|episode| n(episode, "episodeNumber", 0.) as u64)
        .max()
        .unwrap_or(0)
        .saturating_add(1)
        .max(1);
    ensure!(number <= u32::MAX as u64, "分集编号超出范围");
    let id = uid();
    let mut episode = editor::episode(&id, number as usize);
    if !source.title.trim().is_empty() {
        episode["name"] = json!(source.title);
    }
    if !project["episodes"].is_array() {
        project["episodes"] = json!([]);
    }
    project["episodes"]
        .as_array_mut()
        .expect("episodes was an array")
        .push(episode);
    Ok(id)
}

fn project_scene_location(project: &V, scene_id: &str) -> Option<(String, usize, usize)> {
    for (episode_index, episode) in arr(project, "episodes").iter().enumerate() {
        for (scene_index, scene) in arr(episode, "scenes").iter().enumerate() {
            if scene["id"] == scene_id {
                return Some((episode["id"].as_str().unwrap_or_default().to_owned(), episode_index, scene_index));
            }
        }
    }
    None
}

fn replace_scene(project: &mut V, scene_id: &str, updated: V) -> bool {
    for episode in project["episodes"].as_array_mut().into_iter().flatten() {
        for scene in episode["scenes"].as_array_mut().into_iter().flatten() {
            if scene["id"] == scene_id {
                *scene = updated;
                return true;
            }
        }
    }
    false
}

fn append_scene(project: &mut V, episode_id: &str, scene: V) -> bool {
    let Some(episode) = project["episodes"]
        .as_array_mut()
        .and_then(|episodes| episodes.iter_mut().find(|episode| episode["id"] == episode_id))
    else {
        return false;
    };
    if !episode["scenes"].is_array() {
        episode["scenes"] = json!([]);
    }
    episode["scenes"]
        .as_array_mut()
        .expect("scenes was an array")
        .push(scene);
    true
}

fn is_current_accept(scene: &SourceScene) -> bool {
    scene.accepted.is_some() && !scene.stale && scene.status != SceneStatus::Stale
}

fn skip_reason(scene: &SourceScene) -> &'static str {
    if scene.accepted.is_none() {
        "没有已采纳正文"
    } else if scene.stale || scene.status == SceneStatus::Stale {
        "已采纳版本已过期"
    } else {
        "不可导入"
    }
}

fn scene_has_importable(scene: &SourceScene) -> bool {
    scene
        .accepted
        .as_ref()
        .is_some_and(|accepted| accepted.blocks.iter().any(importable))
}

fn accepted_visual_notes(scene: &SourceScene) -> usize {
    scene.accepted.as_ref().map_or(0, |accepted| {
        accepted
            .blocks
            .iter()
            .filter(|block| block.kind == BlockKind::VisualNote)
            .count()
    })
}

fn make_block(source: &ScriptBlock, speaker: Option<String>, instance: Option<String>) -> V {
    let mut block = json!({
        "id": uid(),
        "type": project_block_type(source.kind).unwrap_or("narration"),
        "text": source.text,
        "actions": [],
    });
    if source.kind == BlockKind::Dialogue {
        if let Some(actor) = speaker {
            block["actorId"] = json!(actor);
        }
        block["instanceId"] = json!(instance.unwrap_or_default());
    }
    block
}

fn normalize_speaker(
    source: &ScriptBlock,
    resolution: &BTreeMap<String, ActorResolution>,
    issues: &mut Vec<ImportIssue>,
    scene_id: &str,
    project_actor: &str,
    warned_uncast: &mut BTreeSet<String>,
) -> (Option<String>, bool) {
    if source.kind != BlockKind::Dialogue {
        return (None, false);
    }
    let Some(character) = &source.speaker else {
        if warned_uncast.insert(String::new()) {
            issues.push(scene_issue(
                IssueSeverity::Warning,
                "人物映射",
                scene_id,
                project_actor,
                Some(&source.key),
                "设计对白没有指定人物，将保持未绑定",
                "无法绑定工程人物，需在编辑器中手动选择说话人。",
            ));
        }
        return (None, false);
    };
    let Some(resolution) = resolution.get(character) else {
        return (None, false);
    };
    if resolution.missing {
        return (None, true);
    }
    if resolution.actor.is_none() {
        if warned_uncast.insert(character.clone()) {
            issues.push(scene_issue(
                IssueSeverity::Warning,
                "人物映射",
                scene_id,
                project_actor,
                None,
                "设计人物尚未选角",
                "对白会写入工程文本，但不会自动绑定工程人物或舞台实例。",
            ));
        }
    }
    (resolution.actor.clone(), false)
}

fn scene_issue(
    severity: IssueSeverity,
    category: &'static str,
    source_scene_id: &str,
    project_scene_id: &str,
    block_key: Option<&str>,
    summary: impl Into<String>,
    detail: impl Into<String>,
) -> ImportIssue {
    ImportIssue {
        severity,
        category,
        source_scene_id: Some(source_scene_id.to_owned()),
        project_scene_id: (!project_scene_id.is_empty()).then(|| project_scene_id.to_owned()),
        block_key: block_key.map(str::to_owned),
        summary: summary.into(),
        detail: detail.into(),
    }
}

fn actor_instances(scene: &V, actor: &str) -> Vec<String> {
    if actor.is_empty() {
        return Vec::new();
    }
    arr(&scene["setup"], "objects")
        .iter()
        .filter(|object| object["extraInfo"]["actorId"] == actor)
        .filter_map(|object| object["id"].as_str().map(str::to_owned))
        .collect()
}

fn pick_instance(
    scene: &V,
    actor: Option<&str>,
    scene_id: &str,
    project_scene_id: &str,
    block_key: Option<&str>,
    issues: &mut Vec<ImportIssue>,
) -> Option<String> {
    let actor = actor?;
    let instances = actor_instances(scene, actor);
    match instances.as_slice() {
        [only] => Some(only.clone()),
        [] => {
            issues.push(scene_issue(
                IssueSeverity::Warning,
                "舞台实例",
                scene_id,
                project_scene_id,
                block_key,
                "工程场景缺少对应舞台实例",
                "该对白保留未绑定舞台实例；不会自动创建人物对象。",
            ));
            None
        }
        _ => {
            issues.push(scene_issue(
                IssueSeverity::Warning,
                "舞台实例",
                scene_id,
                project_scene_id,
                block_key,
                "工程场景存在多个对应舞台实例",
                "未自动选择实例；请导入后在编辑器中选择说话人/实例。",
            ));
            None
        }
    }
}

fn invalidate_synthesis(block: &mut V) {
    let mut empty = false;
    if let Some(config) = block.get_mut("ttsConfig").and_then(V::as_object_mut) {
        for key in TTS_KEYS {
            config.remove(key);
        }
        empty = config.is_empty();
    }
    if empty {
        block.as_object_mut().map(|object| object.remove("ttsConfig"));
    }
}

fn text_risk_issues(
    scene: &V,
    source_scene_id: &str,
    project_scene_id: &str,
    source_key: &str,
    old_block: &V,
    old_type: &str,
    issues: &mut Vec<ImportIssue>,
) {
    let config = &old_block["ttsConfig"];
    if config["audioPath"].is_string() {
        issues.push(scene_issue(
            IssueSeverity::Warning,
            "配音",
            source_scene_id,
            project_scene_id,
            Some(source_key),
            "旧配音与修改后的台词不再匹配",
            "已清除工程块对旧配音的引用；媒体文件保留，需在编辑器中重新配音。",
        ));
    }
    let has_lip = config["aaLipKeys"].is_array() || config["aaPerformance"].is_object();
    if has_lip {
        issues.push(scene_issue(
            IssueSeverity::Warning,
            "口型",
            source_scene_id,
            project_scene_id,
            Some(source_key),
            "旧口型/表演层需要重建",
            "旧口型键和绑定旧配音的表演层已失效；手工动作与关键帧保留。",
        ));
    }
    let manual_subtitle = old_block["aaSubtitleCues"].is_array();
    if manual_subtitle {
        issues.push(scene_issue(
            IssueSeverity::Warning,
            "字幕",
            source_scene_id,
            project_scene_id,
            Some(source_key),
            "手工字幕已保留，需人工核对",
            "本段存在手工字幕；导入不会删除用户字幕，需按新台词和配音人工核对。",
        ));
    } else if scene["aaSubtitles"]["enabled"] != false
        && matches!(old_type, "dialogue" | "narration")
    {
        issues.push(scene_issue(
            IssueSeverity::Warning,
            "字幕",
            source_scene_id,
            project_scene_id,
            Some(source_key),
            "自动字幕需要更新",
            "该段没有手工字幕；自动字幕将按新台词和后续配音时间重新计算。",
        ));
    }
}

fn block_change_label(block: &ScriptBlock) -> String {
    match block.kind {
        BlockKind::Dialogue => "对白".into(),
        BlockKind::Narration => "旁白".into(),
        BlockKind::VisualNote => "画面提示".into(),
    }
}

fn plan_new_scene(
    scene: &SourceScene,
    context: &EpisodeContext,
    resolution: &BTreeMap<String, ActorResolution>,
) -> Result<ScenePlanData> {
    let accepted = scene.accepted.as_ref().expect("accepted checked");
    let visual_notes = accepted
        .blocks
        .iter()
        .filter(|block| block.kind == BlockKind::VisualNote)
        .count();
    let blocks = accepted.blocks.iter().filter(|block| importable(block)).collect::<Vec<_>>();
    if blocks.is_empty() {
        return Ok(ScenePlanData {
            status: ScenePrecheck::Skip,
            project_scene_id: None,
            project_episode_id: context.project_episode_id.clone(),
            added_blocks: 0,
            updated_blocks: 0,
            unchanged_blocks: 0,
            removed_blocks: 0,
            visual_notes,
            mapping_changed: false,
            mapping: None,
            scene: None,
            changes: Vec::new(),
            issues: Vec::new(),
        });
    }
    let Some(project_episode_id) = context.project_episode_id.clone() else {
        let mut data = ScenePlanData::blocked(None, None, visual_notes);
        data.issues.push(scene_issue(
            IssueSeverity::Blocking,
            "分集映射",
            &scene.id,
            "",
            None,
            "目标工程分集不存在",
            "请先在分集选项中选择现有分集或新建分集。",
        ));
        return Ok(data);
    };
    let mut issues = Vec::new();
    let mut changes = Vec::new();
    let mut warned_uncast = BTreeSet::new();
    let project_scene_id = uid();
    let mut script = Vec::new();
    let mut block_mapping = BTreeMap::new();
    let mut blocked = false;
    for block in blocks {
        let (speaker, missing) =
            normalize_speaker(block, resolution, &mut issues, &scene.id, &project_scene_id, &mut warned_uncast);
        if missing {
            blocked = true;
            issues.push(scene_issue(
                IssueSeverity::Blocking,
                "人物映射",
                &scene.id,
                &project_scene_id,
                Some(&block.key),
                "已确认的工程人物映射目标不存在",
                "请为该设计人物选择有效工程人物，或明确设为未选角。",
            ));
        }
        let mut project_block = make_block(block, speaker.clone(), None);
        if block.kind == BlockKind::Dialogue {
            project_block["instanceId"] = json!("");
        }
        let text = block.text.clone();
        let block_type = project_block_type(block.kind).unwrap_or("narration");
        changes.push(ChangePreview {
            source_scene_id: scene.id.clone(),
            scene_title: scene.title.clone(),
            block_key: Some(block.key.clone()),
            kind: ChangeKind::Added,
            label: block_change_label(block),
            before: String::new(),
            after: text.clone(),
            note: format!("新场新增 {block_type}；无旧配音"),
        });
        let project_block_hash = project_block_hash(&project_block);
        block_mapping.insert(
            block.key.clone(),
            BlockMapping {
                project_block_id: project_block["id"].as_str().unwrap_or_default().to_owned(),
                source_hash: source_block_hash(block),
                project_hash: project_block_hash,
                project_actor: speaker.unwrap_or_default(),
                extra: BTreeMap::new(),
            },
        );
        script.push(project_block);
    }
    if blocked {
        let mut data = ScenePlanData::blocked(None, Some(project_episode_id), visual_notes);
        data.issues = issues;
        return Ok(data);
    }
    let mut scene_value = editor::blank(&project_scene_id, &scene.title);
    scene_value["script"] = json!(script);
    if let Err(error) = editor::validate(&scene_value) {
        issues.push(scene_issue(
            IssueSeverity::Blocking,
            "工程校验",
            &scene.id,
            &project_scene_id,
            None,
            "新场无法通过工程校验",
            error.to_string(),
        ));
        let mut data = ScenePlanData::blocked(None, Some(project_episode_id), visual_notes);
        data.issues = issues;
        return Ok(data);
    }
    let mapping = SceneMapping {
        project_scene_id: project_scene_id.clone(),
        project_episode_id: project_episode_id.clone(),
        source_revision: accepted.revision,
        source_fingerprint: scene_source_fingerprint(scene),
        title_hash: hash_text(&scene.title),
        block_order: blocks_order(accepted),
        blocks: block_mapping,
        extra: BTreeMap::new(),
    };
    if scene.accepted.as_ref().is_some_and(|accepted| accepted.blocks.iter().any(|b| b.kind == BlockKind::VisualNote)) {
        issues.push(scene_issue(
            IssueSeverity::Info,
            "画面提示",
            &scene.id,
            &project_scene_id,
            None,
            format!("跳过 {visual_notes} 条画面提示"),
            "画面提示保留在设计稿中，不写入工程，也不会伪装成旁白或动作。",
        ));
    }
    let dialogue_count = scene
        .accepted
        .as_ref()
        .map(|accepted| {
            accepted
                .blocks
                .iter()
                .filter(|block| block.kind == BlockKind::Dialogue)
                .count()
        })
        .unwrap_or(0);
    if dialogue_count > 0 {
        issues.push(scene_issue(
            IssueSeverity::Warning,
            "舞台实例",
            &scene.id,
            &project_scene_id,
            None,
            format!("新场没有舞台实例，{dialogue_count} 条对白保持未绑定"),
            "导入不会创建布景、人物对象或动画动作；可在演出阶段另行绑定。",
        ));
    }
    Ok(ScenePlanData {
        status: ScenePrecheck::New,
        project_scene_id: Some(project_scene_id),
        project_episode_id: Some(project_episode_id),
        added_blocks: accepted.blocks.iter().filter(|block| importable(block)).count(),
        updated_blocks: 0,
        unchanged_blocks: 0,
        removed_blocks: 0,
        visual_notes,
        mapping_changed: true,
        mapping: Some(mapping),
        scene: Some(scene_value),
        changes,
        issues,
    })
}

fn plan_existing_scene(
    scene: &SourceScene,
    old_mapping: &SceneMapping,
    project: &V,
    resolution: &BTreeMap<String, ActorResolution>,
) -> Result<ScenePlanData> {
    let accepted = scene.accepted.as_ref().expect("accepted checked");
    let visual_notes = accepted
        .blocks
        .iter()
        .filter(|block| block.kind == BlockKind::VisualNote)
        .count();
    let Some((project_episode_id, _, _)) =
        project_scene_location(project, &old_mapping.project_scene_id)
    else {
        let mut data =
            ScenePlanData::blocked(Some(old_mapping.project_scene_id.clone()), None, visual_notes);
        data.issues.push(scene_issue(
            IssueSeverity::Blocking,
            "工程映射",
            &scene.id,
            &old_mapping.project_scene_id,
            None,
            "映射的工程场景已不存在",
            "请恢复工程场景或重建该场映射；导入不会猜测替代场景。",
        ));
        return Ok(data);
    };
    let Some(current) = project_scene(project, &old_mapping.project_scene_id) else {
        let mut data =
            ScenePlanData::blocked(Some(old_mapping.project_scene_id.clone()), Some(project_episode_id), visual_notes);
        data.issues.push(scene_issue(
            IssueSeverity::Blocking,
            "工程映射",
            &scene.id,
            &old_mapping.project_scene_id,
            None,
            "映射的工程场景已不存在",
            "请恢复工程场景或重建该场映射；导入不会猜测替代场景。",
        ));
        return Ok(data);
    };
    let mut issues = Vec::new();
    let mut changes = Vec::new();
    let mut warned_uncast = BTreeSet::new();
    let source_revision = accepted.revision;
    let source_fingerprint = scene_source_fingerprint(scene);
    if source_revision < old_mapping.source_revision {
        issues.push(scene_issue(
            IssueSeverity::Blocking,
            "来源版本",
            &scene.id,
            &old_mapping.project_scene_id,
            None,
            "来源已采纳版本发生回退",
            format!(
                "工程上次导入版本 {}，当前设计稿版本 {}。",
                old_mapping.source_revision, source_revision
            ),
        ));
    } else if source_revision == old_mapping.source_revision
        && source_fingerprint != old_mapping.source_fingerprint
    {
        issues.push(scene_issue(
            IssueSeverity::Blocking,
            "来源版本",
            &scene.id,
            &old_mapping.project_scene_id,
            None,
            "来源同版本内容不一致",
            format!(
                "版本 {} 的已采纳正文内容与工程上次导入基线不一致。",
                source_revision
            ),
        ));
    }
    let blocks = accepted.blocks.iter().filter(|block| importable(block)).collect::<Vec<_>>();
    let source_keys = blocks.iter().map(|block| block.key.clone()).collect::<Vec<_>>();
    if old_mapping.block_order.iter().filter(|key| source_keys.contains(key)).collect::<Vec<_>>()
        != source_keys
            .iter()
            .filter(|key| old_mapping.block_order.contains(key))
            .collect::<Vec<_>>()
    {
        issues.push(scene_issue(
            IssueSeverity::Blocking,
            "块顺序",
            &scene.id,
            &old_mapping.project_scene_id,
            None,
            "来源调整了已导入块的顺序",
            "为避免改变已有动作和演出时序，本轮不会重排工程块；请先在设计稿恢复顺序或手动合并。",
        ));
    }
    if !issues.is_empty() {
        let mut data =
            ScenePlanData::blocked(Some(old_mapping.project_scene_id.clone()), Some(project_episode_id), visual_notes);
        data.issues = issues;
        return Ok(data);
    }
    let mut updated_scene = current.clone();
    let mut script = current["script"].as_array().cloned().unwrap_or_default();
    let by_id = script
        .iter()
        .enumerate()
        .filter_map(|(index, block)| {
            block["id"]
                .as_str()
                .map(|id| (id.to_owned(), index))
        })
        .collect::<BTreeMap<_, _>>();
    let mut new_blocks = BTreeMap::new();
    let mut anchors = BTreeMap::new();
    let mut new_mapping_blocks = old_mapping.blocks.clone();
    let mut blocked = false;
    let mut added = 0usize;
    let mut updated = 0usize;
    let mut unchanged = 0usize;
    // Missing mapped project blocks are a conflict when the source block still exists.
    for block in &blocks {
        if let Some(mapping) = old_mapping.blocks.get(&block.key)
            && !by_id.contains_key(&mapping.project_block_id)
        {
            blocked = true;
            issues.push(scene_issue(
                IssueSeverity::Blocking,
                "工程映射",
                &scene.id,
                &old_mapping.project_scene_id,
                Some(&block.key),
                "工程中已找不到该块的稳定映射目标",
                format!("工程块 {}（{}）已被删除或替换。", mapping.project_block_id, block.text),
            ));
        }
    }
    // Blocks removed from the accepted design are not deleted automatically.
    for (key, mapping) in &old_mapping.blocks {
        if !source_keys.contains(key) {
            if by_id.contains_key(&mapping.project_block_id) {
                blocked = true;
                issues.push(scene_issue(
                    IssueSeverity::Blocking,
                    "删除风险",
                    &scene.id,
                    &old_mapping.project_scene_id,
                    Some(key),
                    "设计稿删除了工程已有块",
                    format!("工程块 {} 仍存在；默认不删除已有内容和演出。", mapping.project_block_id),
                ));
            } else {
                new_mapping_blocks.remove(key);
            }
        }
    }

    for block in &blocks {
        let Some(old) = old_mapping.blocks.get(&block.key) else {
            let (speaker, missing) = normalize_speaker(
                block,
                resolution,
                &mut issues,
                &scene.id,
                &old_mapping.project_scene_id,
                &mut warned_uncast,
            );
            if missing {
                blocked = true;
                issues.push(scene_issue(
                    IssueSeverity::Blocking,
                    "人物映射",
                    &scene.id,
                    &old_mapping.project_scene_id,
                    Some(&block.key),
                    "已确认的工程人物映射目标不存在",
                    "请为该设计人物选择有效工程人物，或明确设为未选角。",
                ));
            }
            let instance = if block.kind == BlockKind::Dialogue {
                pick_instance(
                    current,
                    speaker.as_deref(),
                    &scene.id,
                    &old_mapping.project_scene_id,
                    Some(&block.key),
                    &mut issues,
                )
            } else {
                None
            };
            let new_block = make_block(block, speaker.clone(), instance);
            let project_block_hash = project_block_hash(&new_block);
            new_blocks.insert(
                block.key.clone(),
                (new_block["id"].as_str().unwrap_or_default().to_owned(), new_block.clone()),
            );
            new_mapping_blocks.insert(
                block.key.clone(),
                BlockMapping {
                    project_block_id: new_block["id"].as_str().unwrap_or_default().to_owned(),
                    source_hash: source_block_hash(block),
                    project_hash: project_block_hash,
                    project_actor: speaker.unwrap_or_default(),
                    extra: BTreeMap::new(),
                },
            );
            anchors.insert(
                block.key.clone(),
                new_block["id"].as_str().unwrap_or_default().to_owned(),
            );
            added += 1;
            changes.push(ChangePreview {
                source_scene_id: scene.id.clone(),
                scene_title: scene.title.clone(),
                block_key: Some(block.key.clone()),
                kind: ChangeKind::Added,
                label: block_change_label(block),
                before: String::new(),
                after: block.text.clone(),
                note: format!("新增 {}", project_block_type(block.kind).unwrap_or("块")),
            });
            continue;
        };
        let Some(&index) = by_id.get(&old.project_block_id) else {
            blocked = true;
            issues.push(scene_issue(
                IssueSeverity::Blocking,
                "工程映射",
                &scene.id,
                &old_mapping.project_scene_id,
                Some(&block.key),
                "工程中已找不到该块的稳定映射目标",
                format!("工程块 {} 已被删除或替换。", old.project_block_id),
            ));
            continue;
        };
        let project_block = &script[index];
        let current_type = project_block["type"].as_str().unwrap_or("narration");
        let current_actor = project_block["actorId"].as_str().unwrap_or_default().to_owned();
        let current_text = project_block["text"].as_str().unwrap_or_default().to_owned();
        let (speaker, missing) = normalize_speaker(
            block,
            resolution,
            &mut issues,
            &scene.id,
            &old_mapping.project_scene_id,
            &mut warned_uncast,
        );
        if missing {
            blocked = true;
            issues.push(scene_issue(
                IssueSeverity::Blocking,
                "人物映射",
                &scene.id,
                &old_mapping.project_scene_id,
                Some(&block.key),
                "已确认的工程人物映射目标不存在",
                "请为该设计人物选择有效工程人物，或明确设为未选角。",
            ));
        }
        let desired_type = project_block_type(block.kind).unwrap_or("narration");
        let desired_actor = if block.kind == BlockKind::Dialogue {
            speaker.clone().unwrap_or_default()
        } else {
            String::new()
        };
        let current_hash = project_block_hash(project_block);
        let mut desired_probe = project_block.clone();
        desired_probe["type"] = json!(desired_type);
        desired_probe["text"] = json!(block.text);
        if block.kind == BlockKind::Dialogue {
            desired_probe.as_object_mut().unwrap().remove("actorId");
            if !desired_actor.is_empty() {
                desired_probe["actorId"] = json!(desired_actor);
            }
        } else {
            desired_probe.as_object_mut().unwrap().remove("actorId");
        }
        let desired_hash = project_block_hash(&desired_probe);
        let source_hash = source_block_hash(block);
        let source_changed = source_hash != old.source_hash;
        let project_changed = current_hash != old.project_hash;
        let mapping_changed = desired_actor != old.project_actor;
        let requested = source_changed || mapping_changed;
        if current_hash == desired_hash {
            if requested {
                new_mapping_blocks.insert(
                    block.key.clone(),
                    BlockMapping {
                        project_block_id: old.project_block_id.clone(),
                        source_hash,
                        project_hash: current_hash,
                        project_actor: desired_actor.clone(),
                        extra: old.extra.clone(),
                    },
                );
            }
            anchors.insert(block.key.clone(), old.project_block_id.clone());
            unchanged += 1;
            continue;
        }
        if requested && project_changed {
            blocked = true;
            issues.push(scene_issue(
                IssueSeverity::Blocking,
                "人工修改",
                &scene.id,
                &old_mapping.project_scene_id,
                Some(&block.key),
                "工程块已被人工修改，且新版设计稿请求修改同一块",
                format!(
                    "工程当前文本：{}\n设计稿文本：{}",
                    current_text, block.text
                ),
            ));
            continue;
        }
        if !requested {
            issues.push(scene_issue(
                IssueSeverity::Warning,
                "人工修改",
                &scene.id,
                &old_mapping.project_scene_id,
                Some(&block.key),
                "工程块已被人工修改，本次未覆盖",
                "设计稿该块未变化；导入保留工程手工修改，不更新其映射基线。",
            ));
            anchors.insert(block.key.clone(), old.project_block_id.clone());
            unchanged += 1;
            continue;
        }
        let previous_type = current_type.to_owned();
        let new_instance = if block.kind == BlockKind::Dialogue {
            if current_type == "dialogue" && current_actor == desired_actor {
                project_block["instanceId"].as_str().map(str::to_owned)
            } else {
                pick_instance(
                    current,
                    speaker.as_deref(),
                    &scene.id,
                    &old_mapping.project_scene_id,
                    Some(&block.key),
                    &mut issues,
                )
            }
        } else {
            None
        };
        let mut new_block = project_block.clone();
        new_block["type"] = json!(desired_type);
        new_block["text"] = json!(block.text);
        if block.kind == BlockKind::Dialogue {
            new_block.as_object_mut().unwrap().remove("actorId");
            if !desired_actor.is_empty() {
                new_block["actorId"] = json!(desired_actor);
            }
            new_block["instanceId"] = json!(new_instance.unwrap_or_default());
        } else {
            new_block.as_object_mut().unwrap().remove("actorId");
            new_block.as_object_mut().unwrap().remove("instanceId");
        }
        invalidate_synthesis(&mut new_block);
        text_risk_issues(
            current,
            &scene.id,
            &old_mapping.project_scene_id,
            &block.key,
            project_block,
            &previous_type,
            &mut issues,
        );
        script[index] = new_block;
        new_mapping_blocks.insert(
            block.key.clone(),
            BlockMapping {
                project_block_id: old.project_block_id.clone(),
                source_hash,
                project_hash: desired_hash,
                project_actor: desired_actor,
                extra: old.extra.clone(),
            },
        );
        anchors.insert(block.key.clone(), old.project_block_id.clone());
        updated += 1;
        changes.push(ChangePreview {
            source_scene_id: scene.id.clone(),
            scene_title: scene.title.clone(),
            block_key: Some(block.key.clone()),
            kind: ChangeKind::Updated,
            label: block_change_label(block),
            before: current_text,
            after: block.text.clone(),
            note: if previous_type != desired_type {
                "类型/文本变化；如有旧配音、口型与自动字幕需重建".into()
            } else if current_actor != old.project_actor {
                "有效配音来源变化；如有旧配音、口型与自动字幕需重建".into()
            } else {
                "台词变化；如有旧配音、口型与自动字幕需重建".into()
            },
        });
    }

    if blocked {
        let mut data = ScenePlanData::blocked(
            Some(old_mapping.project_scene_id.clone()),
            Some(project_episode_id),
            visual_notes,
        );
        data.added_blocks = added;
        data.updated_blocks = updated;
        data.unchanged_blocks = unchanged;
        data.issues = issues;
        data.changes = changes;
        return Ok(data);
    }

    let new_blocks_for_insert = new_blocks
        .into_iter()
        .map(|(key, (_, block))| (key, block))
        .collect::<BTreeMap<_, _>>();
    insert_new_blocks(&mut script, &source_keys, &anchors, &new_blocks_for_insert);
    updated_scene["script"] = json!(script);
    // Title is versioned only by its own baseline, not by the accepted draft revision.
    let source_title_hash = hash_text(&scene.title);
    let project_title = current["title"].as_str().unwrap_or_default();
    let project_title_hash = hash_text(project_title);
    let title_requested = old_mapping.title_hash != source_title_hash;
    let title_changed = project_title != scene.title;
    if title_changed {
        if title_requested && project_title_hash != old_mapping.title_hash && project_title_hash != source_title_hash {
            blocked = true;
            issues.push(scene_issue(
                IssueSeverity::Blocking,
                "标题冲突",
                &scene.id,
                &old_mapping.project_scene_id,
                None,
                "工程标题已被人工修改，设计场次标题也发生了变化",
                format!("工程标题：{project_title}\n设计稿标题：{}", scene.title),
            ));
        } else if title_requested || project_title_hash == old_mapping.title_hash {
            updated_scene["title"] = json!(scene.title);
            changes.push(ChangePreview {
                source_scene_id: scene.id.clone(),
                scene_title: scene.title.clone(),
                block_key: None,
                kind: ChangeKind::Title,
                label: "场次标题".into(),
                before: project_title.to_owned(),
                after: scene.title.clone(),
                note: "标题更新".into(),
            });
        } else {
            issues.push(scene_issue(
                IssueSeverity::Warning,
                "人工修改",
                &scene.id,
                &old_mapping.project_scene_id,
                None,
                "工程场次标题已被人工修改，本次未覆盖",
                "设计稿标题未变化；导入保留工程标题。",
            ));
        }
    }
    let title_hash = if updated_scene["title"].as_str() == Some(scene.title.as_str()) {
        source_title_hash
    } else {
        old_mapping.title_hash.clone()
    };
    if blocked {
        let mut data = ScenePlanData::blocked(
            Some(old_mapping.project_scene_id.clone()),
            Some(project_episode_id),
            visual_notes,
        );
        data.issues = issues;
        data.changes = changes;
        return Ok(data);
    }
    if let Err(error) = editor::validate(&updated_scene) {
        issues.push(scene_issue(
            IssueSeverity::Blocking,
            "工程校验",
            &scene.id,
            &old_mapping.project_scene_id,
            None,
            "修改后的工程场景无法通过校验",
            error.to_string(),
        ));
        let mut data = ScenePlanData::blocked(
            Some(old_mapping.project_scene_id.clone()),
            Some(project_episode_id),
            visual_notes,
        );
        data.issues = issues;
        data.changes = changes;
        return Ok(data);
    }
    if visual_notes > 0 {
        issues.push(scene_issue(
            IssueSeverity::Info,
            "画面提示",
            &scene.id,
            &old_mapping.project_scene_id,
            None,
            format!("跳过 {visual_notes} 条画面提示"),
            "画面提示保留在设计稿中，不写入工程，也不会伪装成旁白或动作。",
        ));
    }
    let mut mapping = old_mapping.clone();
    mapping.project_episode_id = project_episode_id.clone();
    mapping.source_revision = source_revision;
    mapping.source_fingerprint = source_fingerprint;
    mapping.title_hash = title_hash;
    mapping.block_order = source_keys.clone();
    mapping.blocks = new_mapping_blocks;
    let mapping_changed = mapping != *old_mapping;
    let scene_changed = updated_scene != *current;
    let mut removed_blocks = 0;
    if let Some(old_blocks) = old_mapping.blocks.keys().filter(|key| !source_keys.contains(*key)).count().checked_sub(0) {
        removed_blocks = old_blocks;
    }
    let status = if issues.iter().any(|issue| issue.severity == IssueSeverity::Blocking) {
        ScenePrecheck::Conflict
    } else if scene_changed || added > 0 || updated > 0 || title_changed || mapping_changed {
        if scene_changed || added > 0 || updated > 0 || title_changed {
            ScenePrecheck::Update
        } else {
            ScenePrecheck::Unchanged
        }
    } else if blocks.is_empty() && visual_notes > 0 {
        ScenePrecheck::Skip
    } else {
        ScenePrecheck::Unchanged
    };
    if blocks.is_empty() && visual_notes > 0 {
        issues.push(scene_issue(
            IssueSeverity::Warning,
            "空场",
            &scene.id,
            &old_mapping.project_scene_id,
            None,
            "设计稿该场没有可导入的对白或旁白",
            "只包含画面提示；工程场景保持不动。",
        ));
    }
    let mut data = ScenePlanData {
        status,
        project_scene_id: Some(old_mapping.project_scene_id.clone()),
        project_episode_id: Some(project_episode_id),
        added_blocks: added,
        updated_blocks: updated,
        unchanged_blocks: unchanged,
        removed_blocks,
        visual_notes,
        mapping_changed,
        mapping: Some(mapping),
        scene: if scene_changed || title_changed {
            Some(updated_scene)
        } else {
            None
        },
        changes,
        issues,
    };
    if data.status == ScenePrecheck::Skip {
        data.changes.clear();
    }
    Ok(data)
}

fn insert_new_blocks(
    script: &mut Vec<V>,
    source_order: &[String],
    anchors: &BTreeMap<String, String>,
    new_blocks: &BTreeMap<String, V>,
) {
    let mut after: BTreeMap<String, Vec<V>> = BTreeMap::new();
    let mut before: BTreeMap<String, Vec<V>> = BTreeMap::new();
    let mut end = Vec::new();
    for (index, key) in source_order.iter().enumerate() {
        let Some(block) = new_blocks.get(key) else {
            continue;
        };
        let previous = (0..index)
            .rev()
            .find_map(|position| anchors.get(&source_order[position]).cloned());
        let next = ((index + 1)..source_order.len())
            .find_map(|position| anchors.get(&source_order[position]).cloned());
        if let Some(previous) = previous {
            after.entry(previous).or_default().push(block.clone());
        } else if let Some(next) = next {
            before.entry(next).or_default().push(block.clone());
        } else {
            end.push(block.clone());
        }
    }
    let old = std::mem::take(script);
    let mut result = Vec::with_capacity(old.len() + new_blocks.len());
    for block in old {
        let id = block["id"].as_str().unwrap_or_default().to_owned();
        if let Some(items) = before.remove(&id) {
            result.extend(items);
        }
        result.push(block);
        if let Some(items) = after.remove(&id) {
            result.extend(items);
        }
    }
    for items in before.into_values().chain(after.into_values()) {
        result.extend(items);
    }
    result.extend(end);
    *script = result;
}

fn blocks_order(accepted: &screenplay_core::ScriptDraft) -> Vec<String> {
    accepted
        .blocks
        .iter()
        .filter(|block| importable(block))
        .map(|block| block.key.clone())
        .collect()
}

fn project_scene<'a>(project: &'a V, id: &str) -> Option<&'a V> {
    arr(project, "episodes")
        .iter()
        .flat_map(|episode| arr(episode, "scenes"))
        .find(|scene| scene["id"] == id)
}

fn map_changes<K: Ord, T: PartialEq>(old: &BTreeMap<K, T>, new: &BTreeMap<K, T>) -> usize {
    old.keys()
        .chain(new.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|key| old.get(*key) != new.get(*key))
        .count()
}
