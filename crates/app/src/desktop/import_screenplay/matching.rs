use super::*;
use crate::project::{cast, document::push, editor::uid, personal::Store};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone)]
struct Item {
    id: String,
    version: i64,
    preview: V,
    fingerprint: String,
}

#[derive(Clone, Default)]
pub(super) struct Matches {
    items: BTreeMap<String, Item>,
    candidates: BTreeMap<String, Vec<String>>,
    warning: Option<String>,
}

fn norm(name: &str) -> String {
    name.split_whitespace().collect::<String>().to_lowercase()
}

fn names(actor: &V) -> impl Iterator<Item = String> + '_ {
    actor["name"]
        .as_str()
        .into_iter()
        .chain(arr(actor, "aliases").iter().filter_map(V::as_str))
        .map(norm)
        .filter(|s| !s.is_empty())
}

fn origin(actor: &V, id: &str) -> bool {
    let source = &actor["aaLibrarySource"];
    source["root"] == true && source["id"] == id
}

fn models(actor: &V) -> Vec<String> {
    cast::models(actor)
        .iter()
        .enumerate()
        .map(|(i, m)| {
            m["name"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("模型 {}", i + 1))
        })
        .collect()
}

fn stage(labels: &[String], clues: &[String]) -> Option<String> {
    let first = labels.first()?;
    for clue in clues {
        if let Some(label) = labels
            .iter()
            .filter(|s| {
                let key = norm(s);
                !key.is_empty() && clue.contains(&key)
            })
            .max_by_key(|s| s.len())
        {
            return Some(format!("{label}（剧本线索）"));
        }
    }
    Some(format!("{first}（默认首阶段）"))
}

fn root_actor(manifest: &V) -> Result<&V> {
    ensure!(
        manifest["kind"] == "actors" && manifest["key"].is_string(),
        "不是人物素材"
    );
    arr(&manifest["data"], "entries")
        .iter()
        .find(|e| e["kind"] == "actors" && e["item"]["id"] == manifest["key"])
        .map(|e| &e["item"])
        .context("人物清单缺少主角色")
}

impl Matches {
    pub(super) fn scan(source: &LoadedSource, project: &V) -> Self {
        Self::scan_with(source, project, Store::current)
    }

    fn scan_with(source: &LoadedSource, project: &V, open: impl FnOnce() -> Result<Store>) -> Self {
        let mut out = Self::default();
        let mut index = BTreeMap::<String, BTreeSet<String>>::new();
        for c in &source.document.entities.characters {
            for name in std::iter::once(&c.name).chain(&c.aliases) {
                let key = norm(name);
                if !key.is_empty() {
                    index.entry(key).or_default().insert(c.id.clone());
                }
            }
            for a in arr(project, "actors") {
                let Some(id) = a["id"].as_str() else { continue };
                if c.project_actor_id.as_deref() == Some(id)
                    || names(a).any(|n| index.get(&n).is_some_and(|ids| ids.contains(&c.id)))
                {
                    out.add(&c.id, id);
                }
            }
        }
        if !index.is_empty()
            && let Err(err) = open().and_then(|db| out.lookup(&db, project, &index))
        {
            out.warning = Some(format!("全局素材库匹配未完成：{err}。仍可选择工程人物。"));
        }
        out
    }

    fn add(&mut self, source: &str, target: &str) {
        let ids = self.candidates.entry(source.into()).or_default();
        if !ids.iter().any(|id| id == target) {
            ids.push(target.into());
        }
    }

    fn lookup(
        &mut self,
        store: &Store,
        project: &V,
        index: &BTreeMap<String, BTreeSet<String>>,
    ) -> Result<()> {
        // Only fetch full manifests for matching titles. Never read blobs during preview.
        let mut offset = 0;
        let mut seen = BTreeSet::new();
        loop {
            let rows = store.list("", "", offset)?;
            offset += rows.len();
            for row in &rows {
                if row["kind"] != "actors" {
                    continue;
                }
                let title = norm(st(row, "title"));
                let Some(sources) = index.get(&title) else {
                    continue;
                };
                let id = st(row, "id");
                if !seen.insert(id.to_owned()) {
                    continue;
                }
                let version = row["version"].as_i64().context("人物版本无效")?;
                let mut matches: Vec<_> = arr(project, "actors")
                    .iter()
                    .filter(|a| origin(a, id) || names(a).any(|n| n == title))
                    .filter_map(|a| a["id"].as_str().map(str::to_owned))
                    .collect();
                // Never offer a second copy when an alias or a saved project ID
                // already identifies a usable local candidate for this character.
                let needs_copy = |source: &String| {
                    !self
                        .candidates
                        .get(source)
                        .is_some_and(|ids| ids.iter().any(|id| !self.items.contains_key(id)))
                };
                let sources: Vec<_> = sources
                    .iter()
                    .filter(|s| !matches.is_empty() || needs_copy(s))
                    .collect();
                if sources.is_empty() {
                    continue;
                }
                if matches.is_empty() {
                    let manifest = store.get(id, version)?;
                    let actor = root_actor(&manifest)?;
                    let key = uid();
                    // A lightweight, preview-only target. Its ID must never reach commit.
                    let preview =
                        json!({"id":key,"name":actor["name"],"models":cast::models(actor)});
                    self.items.insert(
                        key.clone(),
                        Item {
                            id: id.into(),
                            version,
                            preview,
                            fingerprint: crate::project::document::project_hash(&manifest),
                        },
                    );
                    matches.push(key);
                }
                for source in sources {
                    for target in &matches {
                        self.add(source, target);
                    }
                }
            }
            if rows.len() < 50 {
                break;
            }
        }
        // A renamed local instance can be found on a later catalog page. Give
        // it priority regardless of the order in which aliases were discovered.
        for ids in self.candidates.values_mut() {
            if ids.iter().any(|id| !self.items.contains_key(id)) {
                ids.retain(|id| !self.items.contains_key(id));
            }
        }
        Ok(())
    }

    pub(super) fn count(&self, options: &ImportOptions) -> usize {
        options
            .actors
            .values()
            .flatten()
            .filter(|key| self.items.contains_key(*key))
            .collect::<BTreeSet<_>>()
            .len()
    }

    pub(super) fn preview(
        &self,
        snapshot: &ProjectSnapshot,
        source: &LoadedSource,
        options: &ImportOptions,
    ) -> Result<PreparedImport> {
        if self.count(options) == 0 {
            return screenplay::prepare(snapshot, source, options);
        }
        let mut draft = snapshot.clone();
        for (key, item) in &self.items {
            if options.actors.values().flatten().any(|id| id == key) {
                push(&mut draft.project, "actors", item.preview.clone());
            }
        }
        screenplay::prepare(&draft, source, options)
    }

    pub(super) fn materialize(
        &self,
        store: &Store,
        mut snapshot: ProjectSnapshot,
        source: &LoadedSource,
        mut options: ImportOptions,
    ) -> Result<PreparedImport> {
        let base = snapshot.path.parent().context("工程目录无效")?;
        for (key, item) in &self.items {
            if !options.actors.values().flatten().any(|id| id == key) {
                continue;
            }
            let manifest = store.get(&item.id, item.version)?;
            let actor = root_actor(&manifest)?;
            ensure!(
                crate::project::document::project_hash(&manifest) == item.fingerprint,
                "库人物发生变化，请刷新预览"
            );
            ensure!(
                !arr(&snapshot.project, "actors")
                    .iter()
                    .any(|a| origin(a, &item.id) || names(a).any(|n| n == norm(st(actor, "name")))),
                "已有对应工程人物，请刷新并绑定已有角色"
            );
            let imported = store.import(manifest, base, &mut snapshot.project)?;
            let id = imported["id"].as_str().context("导入人物缺少 ID")?;
            for target in options.actors.values_mut().flatten() {
                if target == key {
                    *target = id.to_owned();
                }
            }
        }
        // Keep the original snapshot hashes for Document's optimistic commit checks.
        let plan = screenplay::prepare(&snapshot, source, &options)?;
        ensure!(plan.can_apply, "选角后的导入预检未通过，请刷新预览");
        Ok(plan)
    }

    pub(super) fn banner(&self, ui: &mut Ui, plan: &PreparedImport) {
        let count = plan
            .actors
            .iter()
            .filter(|a| {
                a.used
                    && (a.project_actor_id.is_none() || a.missing)
                    && self.candidates.contains_key(&a.source_character_id)
            })
            .count();
        if count > 0 {
            ui.colored_label(
                appearance::ACCENT,
                format!("{count} 位人物有候选，去「人物映射」确认绑定"),
            );
        }
        if let Some(reason) = &self.warning {
            ui.colored_label(C::YELLOW, reason);
        }
    }

    pub(super) fn label(&self, target: &Option<String>) -> Option<String> {
        let item = self.items.get(target.as_ref()?)?;
        Some(format!(
            "待复制 · {} v{}",
            st(&item.preview, "name"),
            item.version
        ))
    }

    pub(super) fn show(
        &self,
        ui: &mut Ui,
        actor: &screenplay::ActorPreview,
        state: &State,
        edits: &mut Vec<Edit>,
    ) {
        let source = &actor.source_character_id;
        let mut clues = Vec::new();
        if let Some(doc) = state.source.as_ref().map(|s| &s.document) {
            for scene in &doc.scenes {
                if state.options.selected.contains(&scene.id)
                    && !scene.stale
                    && scene.accepted.is_some()
                {
                    if let Some(entry) = scene.plan.entry_state.get(source) {
                        clues.push(norm(&entry.condition));
                    }
                    if scene.plan.cast.contains(source)
                        || scene.accepted.as_ref().is_some_and(|d| {
                            d.blocks.iter().any(|b| b.speaker.as_ref() == Some(source))
                        })
                    {
                        clues.push(norm(&scene.title));
                    }
                }
            }
            if let Some(c) = doc.entities.characters.iter().find(|c| &c.id == source) {
                clues.extend([norm(&c.identity), norm(&c.description), norm(&c.arc_start)]);
            }
        }
        if let Some(label) = stage(&actor.models, &clues) {
            ui.label(format!("建议上场阶段：{label}"));
        }
        let candidates = self
            .candidates
            .get(source)
            .map(Vec::as_slice)
            .unwrap_or_default();
        if candidates.len() > 1 && actor.project_actor_id.is_none() {
            ui.colored_label(C::YELLOW, "有多个匹配，请核对人物 ID 和阶段后选择。");
        }
        for id in candidates {
            if actor.project_actor_id.as_ref() == Some(id) {
                continue;
            }
            if self.items.contains_key(id)
                && !actor.missing
                && actor
                    .project_actor_id
                    .as_ref()
                    .is_some_and(|target| !self.items.contains_key(target))
            {
                continue;
            }
            let (label, action, item) = if let Some(item) = self.items.get(id) {
                (
                    format!(
                        "全局库 · {} v{} · {}",
                        st(&item.preview, "name"),
                        item.version,
                        item.id
                    ),
                    "复制并绑定",
                    &item.preview,
                )
            } else if let Some(a) = arr(&state.snapshot.project, "actors")
                .iter()
                .find(|a| a["id"] == *id)
            {
                (
                    format!("工程 · {} · {id}", st(a, "name")),
                    "绑定已有角色",
                    a,
                )
            } else {
                continue;
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(label);
                if let Some(s) = stage(&models(item), &clues) {
                    ui.weak(format!("推荐：{s}"));
                }
                if ui.small_button(action).clicked() {
                    edits.push(Edit::Actor {
                        id: source.clone(),
                        target: Some(id.clone()),
                    });
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{document::Document, editor, personal};
    use screenplay_core::{Aascript, BlockKind, InputKind, SceneStatus, ScriptBlock, ScriptDraft};

    fn source() -> LoadedSource {
        let mut document = Aascript::new("云圃", InputKind::Idea);
        let speaker = document.add_character("芽芽");
        document.entities.characters[0].aliases.push("Bud".into());
        let episode = document.add_episode("雨季").unwrap();
        let scene = document.add_scene(&episode, "雨后").unwrap();
        let s = document.scene_mut(&scene).unwrap();
        s.status = SceneStatus::Accepted;
        s.accepted = Some(ScriptDraft {
            revision: 1,
            blocks: vec![ScriptBlock {
                key: "line".into(),
                kind: BlockKind::Dialogue,
                speaker: Some(speaker),
                text: "天晴了。".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        LoadedSource {
            path: "test.aascript".into(),
            file_hash: "a".repeat(64),
            document,
        }
    }

    #[test]
    fn ambiguous_aliases_and_offline_library_do_not_change_mapping() -> Result<()> {
        let source = source();
        let id = &source.document.entities.characters[0].id;
        let project = json!({"actors":[{"id":"one","name":"芽 芽"},{"id":"two","name":" BUD "},{"id":"three","name":"芽芽姐"}]});
        let matches = Matches::scan_with(&source, &project, || anyhow::bail!("离线"));
        assert!(matches.warning.is_some());
        assert_eq!(matches.candidates[id], ["one", "two"]);
        assert_eq!(
            screenplay::default_options(&project, &source)?.actors[id],
            None
        );
        let labels = vec!["晴天".into(), "雨后".into()];
        assert_eq!(
            stage(&labels, &[norm("雨后出门")]).as_deref(),
            Some("雨后（剧本线索）")
        );
        assert_eq!(stage(&labels, &[]).as_deref(), Some("晴天（默认首阶段）"));
        assert_eq!(stage(&[], &[]), None);
        Ok(())
    }

    #[test]
    fn library_choice_is_preview_only_until_commit_and_reuses_renamed_origin() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let library = root.join("library");
        let mut db = Store::open(&library)?;
        let catalog = json!({"actors":[{"id":"actor","name":"Bud","models":[{"id":"m","name":"雨后","characterId":"template"}]}],
            "compositeCharacters":[{"id":"template","name":"雨后","rootCompositeId":"r","objects":[{"id":"r","type":"composite"}]}]});
        let asset = db.prepare(personal::capture(&catalog, "actors", "actor")?, root)?;
        let item = db.publish(asset, None)?;
        let source = source();
        let id = &source.document.entities.characters[0].id;
        let path = root.join("云圃.aaproj");
        editor::create(&path)?;
        let mut doc = Document::open(&path)?;
        let snapshot = doc.screenplay_snapshot();
        let scan = |p: &V| Matches::scan_with(&source, p, || Store::open(&library));
        let matches = scan(&doc.p);
        let target = matches.candidates[id][0].clone();
        let mut options = screenplay::default_options(&doc.p, &source)?;
        assert_eq!(matches.count(&options), 0);
        assert!(
            matches.preview(&snapshot, &source, &options)?.actors[0]
                .project_actor_id
                .is_none()
        );
        options.actors.insert(id.clone(), Some(target.clone()));
        let preview = matches.preview(&snapshot, &source, &options)?;
        assert!(preview.can_apply);
        assert_eq!(preview.actors[0].models, ["雨后"]);
        assert!(arr(&doc.p, "actors").is_empty());
        assert!(arr(&Document::open(&path)?.p, "actors").is_empty());
        let result = matches.materialize(&db, snapshot.clone(), &source, options.clone())?;
        let real = result.actors[0].project_actor_id.as_ref().unwrap();
        assert_ne!(real, &target);
        assert!(!result.candidate.to_string().contains(&target));
        assert_eq!(
            result.candidate["actors"][0]["models"][0]["characterId"],
            result.candidate["compositeCharacters"][0]["id"]
        );
        doc.commit_screenplay_import(
            &result.project_path,
            &result.project_hash,
            &result.project_base_hash,
            result.candidate,
        )?;
        let mut reopened = Document::open(&path)?;
        assert_eq!(arr(&reopened.p, "actors").len(), 1);
        assert_eq!(
            screenplay::default_options(&reopened.p, &source)?.actors[id].as_ref(),
            Some(real)
        );
        reopened.p["actors"][0]["name"] = json!("改过名");
        let reuse = scan(&reopened.p);
        assert!(reuse.items.is_empty());
        assert_eq!(reuse.candidates[id], vec![real.clone()]);
        doc.history(false)?;
        assert!(arr(&doc.p, "actors").is_empty());
        db.flag(&item, "trash")?;
        assert!(
            matches
                .materialize(&db, snapshot, &source, options)
                .is_err()
        );
        assert!(arr(&Document::open(&path)?.p, "actors").is_empty());
        Ok(())
    }
}
