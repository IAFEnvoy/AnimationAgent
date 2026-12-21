//! Versioned project-side mapping for imported screenplay scenes and blocks.
//!
//! The mapping contains stable IDs and content hashes only. It never stores the
//! source path, source text, credentials, chat or any other design payload.

use anyhow::{Context, Result, ensure};
use screenplay_core::{BlockKind, Scene, ScriptBlock};
use serde::{Deserialize, Serialize};
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub(crate) const MAPPING_VERSION: u32 = 1;
pub(crate) const MAPPING_FIELD: &str = "screenplayImport";

fn default_version() -> u32 {
    MAPPING_VERSION
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct ScreenplayMapping {
    #[serde(default = "default_version")]
    pub version: u32,
    pub documents: BTreeMap<String, DocumentMapping>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, V>,
}

impl Default for ScreenplayMapping {
    fn default() -> Self {
        Self {
            version: MAPPING_VERSION,
            documents: BTreeMap::new(),
            extra: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct DocumentMapping {
    /// Design character ID -> project actor ID. Project actor models and voice
    /// settings are never stored or rewritten here.
    pub characters: BTreeMap<String, String>,
    /// Design episode ID -> project episode mapping.
    pub episodes: BTreeMap<String, EpisodeMapping>,
    /// Design scene ID -> project scene and block mapping.
    pub scenes: BTreeMap<String, SceneMapping>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, V>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct EpisodeMapping {
    pub project_episode_id: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, V>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct SceneMapping {
    pub project_scene_id: String,
    pub project_episode_id: String,
    pub source_revision: u64,
    pub source_fingerprint: String,
    pub title_hash: String,
    /// Importable design block keys in the design order at the last application.
    /// This is used to detect reordering, not as an identity substitute.
    pub block_order: Vec<String>,
    pub blocks: BTreeMap<String, BlockMapping>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, V>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct BlockMapping {
    pub project_block_id: String,
    pub source_hash: String,
    pub project_hash: String,
    /// Project actor ID at the last application. Empty means narration or an
    /// intentionally uncast dialogue line.
    pub project_actor: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, V>,
}

pub(crate) fn sha256_bytes(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(crate) fn sha256_value(value: &V) -> String {
    sha256_bytes(&serde_json::to_vec(value).unwrap_or_default())
}

pub(crate) fn hash_text(text: &str) -> String {
    sha256_bytes(text.as_bytes())
}

pub(crate) fn project_block_type(kind: BlockKind) -> Option<&'static str> {
    match kind {
        BlockKind::Dialogue => Some("dialogue"),
        BlockKind::Narration => Some("narration"),
        BlockKind::VisualNote => None,
    }
}

pub(crate) fn importable(block: &ScriptBlock) -> bool {
    project_block_type(block.kind).is_some()
}

pub(crate) fn source_block_hash(block: &ScriptBlock) -> String {
    sha256_value(&json!({
        "type": project_block_type(block.kind),
        "speaker": block.speaker,
        "text": block.text,
    }))
}

pub(crate) fn project_block_hash(block: &V) -> String {
    sha256_value(&json!({
        "type": block["type"].as_str().unwrap_or_default(),
        "actorId": block["actorId"].as_str().unwrap_or_default(),
        "text": block["text"].as_str().unwrap_or_default(),
    }))
}

pub(crate) fn scene_source_fingerprint(scene: &Scene) -> String {
    let Some(accepted) = scene.accepted.as_ref() else {
        return String::new();
    };
    let blocks = accepted
        .blocks
        .iter()
        .filter(|block| importable(block))
        .map(|block| {
            json!({
                "key": block.key,
                "type": project_block_type(block.kind),
                "speaker": block.speaker,
                "text": block.text,
            })
        })
        .collect::<Vec<_>>();
    sha256_value(&json!({"blocks": blocks}))
}

pub(crate) fn read_mapping(project: &V) -> Result<ScreenplayMapping> {
    let Some(value) = project.get(MAPPING_FIELD) else {
        return Ok(ScreenplayMapping {
            version: MAPPING_VERSION,
            ..Default::default()
        });
    };
    ensure!(
        !value.is_null(),
        "工程剧本映射字段无效：{}",
        MAPPING_FIELD
    );
    let mapping: ScreenplayMapping = serde_json::from_value(value.clone())
        .with_context(|| format!("工程剧本映射结构无效：{MAPPING_FIELD}"))?;
    ensure!(
        mapping.version == MAPPING_VERSION,
        "工程剧本映射版本 {} 不受支持（当前支持 {}）",
        mapping.version,
        MAPPING_VERSION
    );
    Ok(mapping)
}

pub(crate) fn write_mapping(project: &mut V, mapping: &ScreenplayMapping) -> Result<()> {
    let value = serde_json::to_value(mapping).context("无法序列化工程剧本映射")?;
    project[MAPPING_FIELD] = value;
    Ok(())
}

