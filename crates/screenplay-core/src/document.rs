use crate::artifact::*;
use crate::package;
use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub const FORMAT: &str = "AnimationAgentScript";
pub const VERSION: u32 = 1;
pub const EXTENSION: &str = "aascript";

static DOCUMENT_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(serde::Serialize, Debug, Clone, PartialEq)]
pub struct Aascript {
    pub script: ScriptFile,
    pub bible: Bible,
    pub entities: Entities,
    pub relations: RelationGraph,
    pub plot: PlotGraph,
    pub ledger: Ledger,
    pub sources: Sources,
    pub references: References,
    pub scenes: Vec<Scene>,
}

impl Aascript {
    pub fn new(title: impl Into<String>, kind: InputKind) -> Self {
        let mut input = InputSpec::default();
        input.kind = kind;
        Self {
            script: ScriptFile {
                format: FORMAT.into(),
                version: VERSION,
                script: ScriptHeader {
                    id: new_document_id(),
                    title: title.into(),
                    language: "zh-CN".into(),
                    input,
                    episodes: Vec::new(),
                    revision: 0,
                    ledger_revision: 0,
                    workflow_stage: WorkflowStage::Intake,
                    workflow: Default::default(),
                    extra: Extras::new(),
                },
                extra: Extras::new(),
            },
            bible: Bible::default(),
            entities: Entities::default(),
            relations: RelationGraph::default(),
            plot: PlotGraph::default(),
            ledger: Ledger::default(),
            sources: Sources::default(),
            references: References::default(),
            scenes: Vec::new(),
        }
    }

    pub fn header(&self) -> &ScriptHeader {
        &self.script.script
    }

    pub fn header_mut(&mut self) -> &mut ScriptHeader {
        &mut self.script.script
    }

    pub fn title(&self) -> &str {
        &self.script.script.title
    }

    pub fn validate(&self) -> Result<()> {
        crate::validation::validate(self)
    }

    pub fn scene(&self, id: &str) -> Option<&Scene> {
        self.scenes.iter().find(|scene| scene.id == id)
    }

    pub fn scene_mut(&mut self, id: &str) -> Option<&mut Scene> {
        self.scenes.iter_mut().find(|scene| scene.id == id)
    }

    pub fn episode(&self, id: &str) -> Option<&Episode> {
        self.script.script.episodes.iter().find(|ep| ep.id == id)
    }

    pub fn episode_mut(&mut self, id: &str) -> Option<&mut Episode> {
        self.script
            .script
            .episodes
            .iter_mut()
            .find(|ep| ep.id == id)
    }

    pub fn character(&self, id: &str) -> Option<&Character> {
        self.entities
            .characters
            .iter()
            .find(|character| character.id == id)
    }

    pub fn character_mut(&mut self, id: &str) -> Option<&mut Character> {
        self.entities
            .characters
            .iter_mut()
            .find(|character| character.id == id)
    }

    pub fn add_character(&mut self, name: &str) -> String {
        let existing = self.entities.characters.iter().map(|c| c.id.clone());
        let id = next_id("char_", 4, existing);
        self.entities.characters.push(Character {
            id: id.clone(),
            name: name.into(),
            ..Character::default()
        });
        id
    }

    pub fn remove_character(&mut self, id: &str) -> Result<usize> {
        ensure!(
            self.entities.characters.iter().any(|c| c.id == id),
            "找不到人物"
        );
        ensure!(
            self.ledger.entries.iter().all(|e| e.character_id != id),
            "人物已写入连续性账本，不能删除"
        );
        ensure!(
            self.relations
                .relations
                .iter()
                .all(|r| r.from != id && r.to != id),
            "人物仍有关系边，请先删除相关关系"
        );
        ensure!(
            self.plot
                .events
                .iter()
                .all(|e| e.participants.iter().all(|p| p != id)),
            "人物仍被事件引用，请先处理相关事件"
        );
        for scene in &self.scenes {
            if scene.status.is_accepted() || scene.accepted.is_some() {
                ensure!(
                    !scene.plan.cast.iter().any(|character| character == id),
                    "人物仍在已采纳场次的规划中，不能删除"
                );
                ensure!(
                    scene
                        .plan
                        .beats
                        .iter()
                        .all(|beat| !beat.who.iter().any(|character| character == id)),
                    "人物仍在已采纳场次的节拍中，不能删除"
                );
                ensure!(
                    !scene.plan.entry_state.contains_key(id)
                        && !scene.plan.exit_state.contains_key(id),
                    "人物仍在已采纳场次的状态中，不能删除"
                );
                ensure!(
                    scene.accepted.as_ref().is_none_or(|d| {
                        d.blocks
                            .iter()
                            .all(|b| b.speaker.as_deref() != Some(id))
                    }),
                    "人物仍是已采纳对白的说话人，不能删除"
                );
            }
        }
        let mut cleared = 0;
        let mut removed = false;
        self.entities.characters.retain(|character| {
            if character.id == id {
                removed = true;
                false
            } else {
                true
            }
        });
        ensure!(removed, "找不到人物");
        for scene in &mut self.scenes {
            scene.plan.cast.retain(|c| c != id);
            for beat in &mut scene.plan.beats {
                beat.who.retain(|c| c != id);
            }
            scene.plan.entry_state.remove(id);
            scene.plan.exit_state.remove(id);
            if let Some(draft) = &mut scene.draft {
                for block in &mut draft.blocks {
                    if block.speaker.as_deref() == Some(id) {
                        block.speaker = None;
                        cleared += 1;
                    }
                }
            }
        }
        for card in &mut self.sources.cards {
            card.characters.retain(|c| c != id);
        }
        Ok(cleared)
    }

    pub fn add_episode(&mut self, title: &str) -> Result<String> {
        let mut number = self
            .script
            .script
            .episodes
            .iter()
            .map(|ep| ep.number)
            .max()
            .unwrap_or(0)
            .saturating_add(1)
            .max(1);
        let serial = crate::serial::binding(self)?;
        if let Some(b) = &serial {
            anyhow::ensure!(self.header().episodes.is_empty(), "此稿仅用于一集，请在连载总稿中新增分集");
            number = b.number;
        }
        let existing: HashSet<&str> = self
            .script
            .script
            .episodes
            .iter()
            .map(|ep| ep.id.as_str())
            .collect();
        let mut id = format!("ep{number:02}");
        while existing.contains(id.as_str())
            || self.script.script.episodes.iter().any(|e| e.number == number)
        {
            number = number.saturating_add(1);
            id = format!("ep{number:02}");
        }
        self.script.script.episodes.push(Episode {
            id: id.clone(),
            number,
            title: serial.and_then(|b| b.title).unwrap_or_else(|| title.into()),
            ..Episode::default()
        });
        Ok(id)
    }

    pub fn remove_episode(&mut self, id: &str) -> Result<()> {
        ensure!(
            self.script.script.episodes.iter().any(|ep| ep.id == id),
            "找不到分集"
        );
        ensure!(
            self.scenes.iter().all(|scene| scene.episode_id != id),
            "分集内仍有场次，请先删除场次"
        );
        self.script
            .script
            .episodes
            .retain(|episode| episode.id != id);
        self.sync_script_index();
        Ok(())
    }

    pub fn add_scene(&mut self, episode_id: &str, title: &str) -> Result<String> {
        ensure!(self.episode(episode_id).is_some(), "分集不存在");
        let order = self
            .scenes
            .iter()
            .filter(|scene| scene.episode_id == episode_id)
            .map(|scene| scene.order)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        let prefix = format!("{episode_id}_sc");
        let existing = self.scenes.iter().map(|scene| scene.id.clone());
        let id = next_id(&prefix, 2, existing);
        self.scenes.push(Scene {
            id: id.clone(),
            episode_id: episode_id.into(),
            order,
            title: title.into(),
            status: SceneStatus::Planned,
            plan: ScenePlan::default(),
            draft: Some(ScriptDraft::default()),
            accepted: None,
            audit: AuditState::default(),
            project_scene_id: None,
            project_revision: None,
            block_map: Default::default(),
            stale: false,
            previous_draft: None,
            continuity: None,
            extra: Extras::new(),
        });
        self.sync_script_index();
        Ok(id)
    }

    pub fn remove_scene(&mut self, id: &str) -> Result<()> {
        let Some(scene) = self.scene(id) else {
            bail!("找不到场次");
        };
        ensure!(!scene.status.is_accepted(), "已采纳场次不能直接删除");
        ensure!(
            scene.accepted.is_none(),
            "场次保留了已采纳正文，不能直接删除"
        );
        ensure!(
            self.ledger.entries.iter().all(|e| e.scene_id != id),
            "场次已写入连续性账本，不能删除"
        );
        ensure!(
            self.relations.relations.iter().all(|r| {
                r.valid_from != id && r.valid_until.as_deref() != Some(id)
            }),
            "场次仍被人物关系引用，不能删除"
        );
        ensure!(
            self.plot
                .events
                .iter()
                .all(|e| e.scene_id.as_deref() != Some(id)),
            "场次仍被剧情事件引用，不能删除"
        );
        ensure!(
            self.plot.threads.iter().all(|t| {
                t.setup_scene.as_deref() != Some(id)
                    && t.due_scene.as_deref() != Some(id)
                    && t.payoff_scene.as_deref() != Some(id)
            }),
            "场次仍被伏笔或剧情线程引用，不能删除"
        );
        let episode = self
            .scene(id)
            .map(|s| s.episode_id.clone())
            .context("找不到场次")?;
        self.scenes.retain(|scene| scene.id != id);
        self.renumber_episode(&episode);
        self.sync_script_index();
        Ok(())
    }

    pub fn move_scene(&mut self, id: &str, direction: i32) -> Result<bool> {
        let episode = self
            .scene(id)
            .map(|s| s.episode_id.clone())
            .context("找不到场次")?;
        let mut ids = self
            .scenes
            .iter()
            .filter(|scene| scene.episode_id == episode)
            .map(|scene| (scene.order, scene.id.clone()))
            .collect::<Vec<_>>();
        ids.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let Some(position) = ids.iter().position(|(_, scene_id)| scene_id == id) else {
            bail!("找不到场次");
        };
        let target = position as isize + direction as isize;
        if target < 0 || target >= ids.len() as isize {
            return Ok(false);
        }
        ids.swap(position, target as usize);
        for (index, (_, scene_id)) in ids.iter().enumerate() {
            if let Some(scene) = self.scene_mut(scene_id) {
                scene.order = index as u32 + 1;
            }
        }
        self.sync_script_index();
        Ok(true)
    }

    fn renumber_episode(&mut self, episode_id: &str) {
        let mut ids = self
            .scenes
            .iter()
            .filter(|scene| scene.episode_id == episode_id)
            .map(|scene| (scene.order, scene.id.clone()))
            .collect::<Vec<_>>();
        ids.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        for (index, (_, id)) in ids.into_iter().enumerate() {
            if let Some(scene) = self.scene_mut(&id) {
                scene.order = index as u32 + 1;
            }
        }
    }

    /// Rebuild the ordered scene index from the authoritative scene files while
    /// keeping unknown extension fields already attached to an index entry.
    pub fn sync_script_index(&mut self) {
        let mut fresh = Vec::with_capacity(self.script.script.episodes.len());
        for episode in &self.script.script.episodes {
            let old = episode
                .scenes
                .iter()
                .map(|entry| (entry.id.clone(), entry.clone()))
                .collect::<std::collections::BTreeMap<_, _>>();
            let mut scenes = self
                .scenes
                .iter()
                .filter(|scene| scene.episode_id == episode.id)
                .map(|scene| {
                    (
                        scene.order,
                        scene.id.clone(),
                        scene.title.clone(),
                        scene.status,
                    )
                })
                .collect::<Vec<_>>();
            scenes.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            let mut entries = Vec::with_capacity(scenes.len());
            for (order, id, title, status) in scenes {
                let mut entry = old.get(&id).cloned().unwrap_or_default();
                entry.id = id;
                entry.order = order;
                entry.title = title;
                entry.status = status;
                entries.push(entry);
            }
            fresh.push(entries);
        }
        for (episode, entries) in self
            .script
            .script
            .episodes
            .iter_mut()
            .zip(fresh.into_iter())
        {
            episode.scenes = entries;
        }
        // The scene vector itself has no independent order; keeping it in
        // episode/order sequence makes a save/reopen round trip deterministic.
        let mut positions = HashMap::new();
        for (episode_index, episode) in self.script.script.episodes.iter().enumerate() {
            for summary in &episode.scenes {
                positions.insert(
                    summary.id.clone(),
                    (episode_index, summary.order, summary.id.clone()),
                );
            }
        }
        self.scenes.sort_by_key(|scene| {
            positions
                .get(&scene.id)
                .cloned()
                .unwrap_or((usize::MAX, scene.order, scene.id.clone()))
        });
    }

    pub fn add_relation(
        &mut self,
        from: &str,
        to: &str,
        kind: &str,
        state: &str,
        valid_from: &str,
    ) -> Result<String> {
        ensure!(self.entity_exists(from), "关系起点不存在");
        ensure!(self.entity_exists(to), "关系终点不存在");
        ensure!(self.scene(valid_from).is_some(), "关系起始场次不存在");
        let existing = self.relations.relations.iter().map(|r| r.id.clone());
        let id = next_id("rel_", 4, existing);
        self.relations.relations.push(Relation {
            id: id.clone(),
            from: from.into(),
            to: to.into(),
            kind: kind.into(),
            state: state.into(),
            valid_from: valid_from.into(),
            ..Relation::default()
        });
        Ok(id)
    }

    pub fn remove_relation(&mut self, id: &str) -> Result<()> {
        let before = self.relations.relations.len();
        self.relations.relations.retain(|r| r.id != id);
        ensure!(self.relations.relations.len() != before, "找不到关系");
        Ok(())
    }

    fn entity_exists(&self, id: &str) -> bool {
        self.entities.characters.iter().any(|c| c.id == id)
            || self.entities.locations.iter().any(|c| c.id == id)
            || self.entities.organizations.iter().any(|c| c.id == id)
            || self.entities.props.iter().any(|c| c.id == id)
    }

    pub fn add_constraint(&mut self, text: &str) -> String {
        let existing = self
            .script
            .script
            .input
            .constraints
            .iter()
            .map(|c| c.id.clone());
        let id = next_id("constraint_", 3, existing);
        self.script
            .script
            .input
            .constraints
            .push(Constraint {
                id: id.clone(),
                text: text.into(),
                origin: FactOrigin::User,
                extra: Extras::new(),
            });
        id
    }

    pub fn add_world_rule(&mut self, text: &str) -> String {
        let existing = self.bible.world_rules.iter().map(|r| r.id.clone());
        let id = next_id("rule_", 3, existing);
        self.bible.world_rules.push(WorldRule {
            id: id.clone(),
            text: text.into(),
            origin: FactOrigin::User,
            evidence: Vec::new(),
            extra: Extras::new(),
        });
        id
    }

    pub fn add_style_rule(&mut self, text: &str) -> String {
        let existing = self.bible.style.rules.iter().map(|r| r.id.clone());
        let id = next_id("style_", 3, existing);
        self.bible.style.rules.push(StyleRule {
            id: id.clone(),
            text: text.into(),
            extra: Extras::new(),
        });
        id
    }

    pub fn add_block(&mut self, scene_id: &str, kind: BlockKind) -> Result<String> {
        let key = {
            let scene = self.scene_mut(scene_id).context("找不到场次")?;
            if scene.draft.is_none() {
                scene.draft = Some(ScriptDraft::default());
            }
            let draft = scene.draft.as_mut().expect("draft initialized above");
            let prefix = match kind {
                BlockKind::Dialogue => "d",
                BlockKind::Narration => "n",
                BlockKind::VisualNote => "v",
            };
            let existing = draft.blocks.iter().map(|block| block.key.clone());
            let key = next_id(prefix, 1, existing);
            draft.blocks.push(ScriptBlock {
                key: key.clone(),
                kind,
                origin: FactOrigin::User,
                extra: Extras::new(),
                ..ScriptBlock::default()
            });
            if scene.status == SceneStatus::Planned {
                scene.status = SceneStatus::Drafted;
            }
            key
        };
        self.sync_script_index();
        Ok(key)
    }

    pub fn remove_block(&mut self, scene_id: &str, key: &str) -> Result<()> {
        let scene = self.scene_mut(scene_id).context("找不到场次")?;
        let draft = scene.draft.as_mut().context("场次没有草稿")?;
        let before = draft.blocks.len();
        draft.blocks.retain(|block| block.key != key);
        ensure!(draft.blocks.len() != before, "找不到剧本块");
        Ok(())
    }

    pub fn move_block(&mut self, scene_id: &str, key: &str, direction: i32) -> Result<bool> {
        let scene = self.scene_mut(scene_id).context("找不到场次")?;
        let draft = scene.draft.as_mut().context("场次没有草稿")?;
        let Some(position) = draft.blocks.iter().position(|block| block.key == key) else {
            bail!("找不到剧本块");
        };
        let target = position as isize + direction as isize;
        if target < 0 || target >= draft.blocks.len() as isize {
            return Ok(false);
        }
        draft.blocks.swap(position, target as usize);
        Ok(true)
    }

    pub fn add_beat(&mut self, scene_id: &str) -> Result<String> {
        let scene = self.scene_mut(scene_id).context("找不到场次")?;
        let existing = scene.plan.beats.iter().map(|beat| beat.id.clone());
        let id = next_id("b", 1, existing);
        scene.plan.beats.push(Beat {
            id: id.clone(),
            origin: FactOrigin::User,
            extra: Extras::new(),
            ..Beat::default()
        });
        Ok(id)
    }

    pub fn remove_beat(&mut self, scene_id: &str, id: &str) -> Result<()> {
        let scene = self.scene_mut(scene_id).context("找不到场次")?;
        ensure!(
            scene.accepted.as_ref().is_none_or(|accepted| {
                accepted
                    .blocks
                    .iter()
                    .all(|block| block.beat.as_deref() != Some(id))
            }),
            "已采纳正文仍引用该节拍，不能删除"
        );
        let before = scene.plan.beats.len();
        scene.plan.beats.retain(|beat| beat.id != id);
        ensure!(scene.plan.beats.len() != before, "找不到节拍");
        if let Some(draft) = &mut scene.draft {
            for block in &mut draft.blocks {
                if block.beat.as_deref() == Some(id) {
                    block.beat = None;
                }
            }
        }
        Ok(())
    }

    pub fn move_beat(&mut self, scene_id: &str, id: &str, direction: i32) -> Result<bool> {
        let scene = self.scene_mut(scene_id).context("找不到场次")?;
        let Some(position) = scene.plan.beats.iter().position(|beat| beat.id == id) else {
            bail!("找不到节拍");
        };
        let target = position as isize + direction as isize;
        if target < 0 || target >= scene.plan.beats.len() as isize {
            return Ok(false);
        }
        scene.plan.beats.swap(position, target as usize);
        Ok(true)
    }

    pub fn attach_external_source(
        &mut self,
        path: &Path,
        fingerprint: &FileFingerprint,
    ) -> Result<String> {
        let title = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("来源文件")
            .to_owned();
        let path_text = path.to_str().context("来源路径不是有效的 UTF-8")?;
        let existing_ref = self.references.files.iter().map(|r| r.id.clone());
        let reference_id = next_id("ref_", 4, existing_ref);
        let existing_source = self.sources.materials.iter().map(|m| m.id.clone());
        let source_id = next_id("src_", 4, existing_source);
        self.references.files.push(ExternalReference {
            id: reference_id.clone(),
            title: title.clone(),
            path: path_text.into(),
            size: fingerprint.size,
            sha256: fingerprint.sha256.clone(),
            extra: Extras::new(),
        });
        self.sources.materials.push(SourceMaterial {
            id: source_id.clone(),
            title,
            origin: FactOrigin::Source,
            content: None,
            external_reference: Some(reference_id),
            char_count: None,
            extra: Extras::new(),
        });
        if !self
            .script
            .script
            .input
            .source_refs
            .contains(&source_id)
        {
            self.script.script.input.source_refs.push(source_id.clone());
        }
        Ok(source_id)
    }

    pub fn word_count(&self) -> usize {
        self.scenes
            .iter()
            .filter_map(|scene| scene.draft.as_ref().or(scene.accepted.as_ref()))
            .flat_map(|draft| draft.blocks.iter())
            .map(|block| block.text.chars().count())
            .sum()
    }

    pub fn normalize_reference_paths(
        &mut self,
        current_document: Option<&Path>,
        target: &Path,
    ) -> Result<()> {
        let target_dir = target
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let target_dir =
            std::fs::canonicalize(target_dir).unwrap_or_else(|_| target_dir.to_path_buf());
        let current_dir = current_document
            .and_then(Path::parent)
            .map(std::fs::canonicalize)
            .transpose()
            .ok()
            .flatten();
        for reference in &mut self.references.files {
            let path = Path::new(&reference.path);
            let source = if path.is_absolute() {
                path.to_path_buf()
            } else if let Some(current) = &current_dir {
                current.join(path)
            } else {
                // An unsaved document may carry a relative path chosen before a
                // destination exists. Leave it untouched until it can be resolved.
                continue;
            };
            let relative = relative_path(&target_dir, &source);
            reference.path = relative.to_string_lossy().replace('\\', "/");
        }
        Ok(())
    }
}

fn relative_path(root: &Path, file: &Path) -> std::path::PathBuf {
    let root_components = root.components().collect::<Vec<_>>();
    let file_components = file.components().collect::<Vec<_>>();
    let common = root_components
        .iter()
        .zip(file_components.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let up = root_components.len().saturating_sub(common);
    if common >= 2 && up <= 3 {
        let mut result = std::path::PathBuf::new();
        for _ in 0..up {
            result.push("..");
        }
        result.extend(file_components.into_iter().skip(common));
        result
    } else {
        file.to_path_buf()
    }
}

pub fn next_id(
    prefix: &str,
    width: usize,
    existing: impl IntoIterator<Item = String>,
) -> String {
    let existing = existing.into_iter().collect::<HashSet<_>>();
    for number in 1u64.. {
        let candidate = format!("{prefix}{number:0width$}");
        if !existing.contains(&candidate) {
            return candidate;
        }
    }
    unreachable!("u64 id space exhausted")
}

fn new_document_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let sequence = DOCUMENT_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut hash = Sha256::new();
    hash.update(nanos.to_le_bytes());
    hash.update(std::process::id().to_le_bytes());
    hash.update(sequence.to_le_bytes());
    format!("scr_{:x}", hash.finalize())
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path)
        .with_context(|| format!("无法读取文件：{}", path.display()))?;
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash)
        .with_context(|| format!("读取文件失败：{}", path.display()))?;
    Ok(format!("{:x}", hash.finalize()))
}

pub fn fingerprint_file(path: &Path) -> Result<FileFingerprint> {
    let metadata = std::fs::metadata(path)
        .with_context(|| format!("无法读取来源文件信息：{}", path.display()))?;
    ensure!(metadata.is_file(), "来源路径不是文件");
    let sha256 = sha256_file(path)?;
    Ok(FileFingerprint {
        size: metadata.len(),
        sha256,
    })
}

pub fn validate_package_format(document: &Aascript) -> Result<()> {
    ensure!(
        document.script.format == FORMAT,
        "不是 AnimationAgentScript 剧本文件"
    );
    package::check_version(document.script.version)
}
