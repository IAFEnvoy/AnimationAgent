//! Read-only `.aascript` import planning and transactional application for the
//! animation project.
//!
//! The adapter only reads saved screenplay snapshots through `screenplay-core`.
//! It never acquires the screenplay write lock, never executes its workflow and
//! never reads source novels or external source files.

mod mapping;
mod plan;

use mapping::{ScreenplayMapping, read_mapping};
use screenplay_core::Aascript;
use serde_json::Value as V;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum EpisodeTarget {
    New,
    Existing(String),
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ImportOptions {
    pub selected: BTreeSet<String>,
    pub actors: BTreeMap<String, Option<String>>,
    pub episodes: BTreeMap<String, EpisodeTarget>,
}

#[derive(Clone, Debug)]
pub(crate) struct LoadedSource {
    pub path: PathBuf,
    pub file_hash: String,
    pub document: Aascript,
}

impl LoadedSource {
    pub(crate) fn document_id(&self) -> &str {
        &self.document.header().id
    }

    pub(crate) fn title(&self) -> &str {
        &self.document.header().title
    }

    pub(crate) fn accepted_scene_count(&self) -> usize {
        self.document
            .scenes
            .iter()
            .filter(|scene| scene.accepted.is_some())
            .count()
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ProjectSnapshot {
    pub path: PathBuf,
    pub name: String,
    pub project: V,
    pub current_hash: String,
    pub base_hash: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScenePrecheck {
    New,
    Update,
    Unchanged,
    Skip,
    Conflict,
    NotSelected,
}

impl ScenePrecheck {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::New => "新增",
            Self::Update => "更新",
            Self::Unchanged => "无变化",
            Self::Skip => "跳过",
            Self::Conflict => "冲突",
            Self::NotSelected => "未选择",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IssueSeverity {
    Info,
    Warning,
    Blocking,
}

impl IssueSeverity {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Info => "提示",
            Self::Warning => "警告",
            Self::Blocking => "阻断",
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ImportIssue {
    pub severity: IssueSeverity,
    pub category: &'static str,
    pub source_scene_id: Option<String>,
    pub project_scene_id: Option<String>,
    pub block_key: Option<String>,
    pub summary: String,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChangeKind {
    Added,
    Updated,
    Title,
}

impl ChangeKind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Added => "新增",
            Self::Updated => "更新",
            Self::Title => "标题",
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ChangePreview {
    pub source_scene_id: String,
    pub scene_title: String,
    pub block_key: Option<String>,
    pub kind: ChangeKind,
    pub label: String,
    pub before: String,
    pub after: String,
    pub note: String,
}

#[derive(Clone, Debug)]
pub(crate) struct ScenePreview {
    pub source_episode_id: String,
    pub source_scene_id: String,
    pub title: String,
    pub order: u32,
    pub selectable: bool,
    pub selected: bool,
    pub status: ScenePrecheck,
    pub skip_reason: Option<String>,
    pub project_scene_id: Option<String>,
    pub added_blocks: usize,
    pub updated_blocks: usize,
    pub unchanged_blocks: usize,
    pub removed_blocks: usize,
    pub visual_notes: usize,
    pub mapping_changed: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct EpisodePreview {
    pub source_episode_id: String,
    pub title: String,
    pub target: EpisodeTarget,
    pub target_editable: bool,
    pub target_label: String,
    pub issue: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct ActorPreview {
    pub source_character_id: String,
    pub source_name: String,
    pub project_actor_id: Option<String>,
    pub models: Vec<String>,
    pub voice: String,
    pub missing: bool,
    pub same_name: Vec<String>,
    pub used: bool,
    pub issue: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct PreparedImport {
    pub source_path: PathBuf,
    pub source_file_hash: String,
    pub source_title: String,
    pub project_path: PathBuf,
    pub project_name: String,
    pub project_hash: String,
    pub project_base_hash: String,
    pub candidate: V,
    pub episodes: Vec<EpisodePreview>,
    pub scenes: Vec<ScenePreview>,
    pub actors: Vec<ActorPreview>,
    pub changes: Vec<ChangePreview>,
    pub issues: Vec<ImportIssue>,
    pub accepted_scenes: usize,
    pub selected_scenes: usize,
    pub new_scenes: usize,
    pub updated_scenes: usize,
    pub unchanged_scenes: usize,
    pub skipped_scenes: usize,
    pub conflict_scenes: usize,
    pub mapping_changes: usize,
    pub focus_scene_id: Option<String>,
    pub can_apply: bool,
}

pub(crate) fn load_source(path: &Path) -> anyhow::Result<LoadedSource> {
    use anyhow::{Context, ensure};
    ensure!(
        path.extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("aascript")),
        "请选择 .aascript 剧本设计文件"
    );
    let before = screenplay_core::sha256_file(path)?;
    let document = screenplay_core::package::read(path)
        .with_context(|| format!("无法读取剧本设计：{}", path.display()))?;
    document
        .validate()
        .with_context(|| format!("剧本设计校验失败：{}", path.display()))?;
    ensure!(
        !document.header().id.trim().is_empty(),
        "剧本设计缺少稳定文档 ID"
    );
    let after = screenplay_core::sha256_file(path)?;
    ensure!(
        before == after,
        "剧本设计在读取期间发生变化，请刷新预览"
    );
    Ok(LoadedSource {
        path: path.to_owned(),
        file_hash: before,
        document,
    })
}

pub(crate) fn default_options(
    project: &V,
    source: &LoadedSource,
) -> anyhow::Result<ImportOptions> {
    let mapping = read_mapping(project)?;
    let document = mapping.documents.get(source.document_id());
    let selected = source
        .document
        .scenes
        .iter()
        .filter(|scene| scene.accepted.is_some() && !scene.stale)
        .map(|scene| scene.id.clone())
        .collect();
    let actors = source
        .document
        .entities
        .characters
        .iter()
        .map(|character| {
            (
                character.id.clone(),
                document.and_then(|document| document.characters.get(&character.id).cloned()),
            )
        })
        .collect();
    let mut episodes = BTreeMap::new();
    for episode in &source.document.script.script.episodes {
        let mapped = document
            .and_then(|document| document.episodes.get(&episode.id))
            .map(|episode| episode.project_episode_id.clone());
        let target = match mapped {
            Some(id) if project_episode(project, &id).is_some() => EpisodeTarget::Existing(id),
            _ => EpisodeTarget::New,
        };
        episodes.insert(episode.id.clone(), target);
    }
    Ok(ImportOptions {
        selected,
        actors,
        episodes,
    })
}

pub(crate) fn prepare(
    project: &ProjectSnapshot,
    source: &LoadedSource,
    options: &ImportOptions,
) -> anyhow::Result<PreparedImport> {
    plan::prepare(project, source, options)
}

pub(crate) fn verify_source_unchanged(plan: &PreparedImport) -> anyhow::Result<()> {
    use anyhow::{Context, ensure};
    let hash = screenplay_core::sha256_file(&plan.source_path)
        .with_context(|| format!("无法重新读取剧本设计：{}", plan.source_path.display()))?;
    ensure!(
        hash == plan.source_file_hash,
        "剧本设计在预览后发生了变化，请刷新预览"
    );
    Ok(())
}

pub(crate) fn mapping_of(project: &V) -> anyhow::Result<ScreenplayMapping> {
    read_mapping(project)
}

fn project_episode<'a>(project: &'a V, id: &str) -> Option<&'a V> {
    project["episodes"]
        .as_array()?
        .iter()
        .find(|episode| episode["id"] == id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mapping::write_mapping;
    use screenplay_core::InputKind;

    #[test]
    fn default_options_never_binds_by_name_or_path() {
        let source = LoadedSource {
            path: PathBuf::from("甲.aascript"),
            file_hash: String::new(),
            document: {
                let mut doc = Aascript::new("剧本", InputKind::Idea);
                doc.add_character("林夏");
                doc
            },
        };
        let project = serde_json::json!({
            "actors":[{"id":"a1","name":"林夏","models":[],"voice":{}}],
            "episodes":[]
        });
        let options = default_options(&project, &source).unwrap();
        assert_eq!(
            options.actors.get(&source.document.entities.characters[0].id),
            Some(&None)
        );
    }

    #[test]
    fn mapping_roundtrip_keeps_unknown_fields() {
        let mut project = serde_json::json!({
            "screenplayImport": {
                "version": 1,
                "future": {"keep": true},
                "documents": {
                    "doc": {"futureDocument": 7, "characters": {"c":"a"}}
                }
            }
        });
        let mapping = read_mapping(&project).unwrap();
        let mut changed = mapping.clone();
        changed
            .documents
            .entry("doc".into())
            .or_default()
            .characters
            .insert("c2".into(), "a2".into());
        write_mapping(&mut project, &changed).unwrap();
        assert_eq!(project["screenplayImport"]["future"]["keep"], true);
        assert_eq!(
            project["screenplayImport"]["documents"]["doc"]["futureDocument"],
            7
        );
        assert_eq!(
            project["screenplayImport"]["documents"]["doc"]["characters"]["c2"],
            "a2"
        );
    }

    #[test]
    fn future_mapping_version_is_rejected() {
        let project = serde_json::json!({"screenplayImport": {"version": 99}});
        assert!(read_mapping(&project).is_err());
    }
}
