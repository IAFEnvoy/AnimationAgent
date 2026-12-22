use crate::project::document::Document;
use crate::project::editor;
use crate::project::screenplay::{
    self, EpisodeTarget, IssueSeverity, PreparedImport, ScenePrecheck,
};
use screenplay_core::{
    Aascript, BlockKind, InputKind, SceneStatus, ScriptBlock, ScriptDraft, ScriptSession,
};
use serde_json::{Value as V, json};
use std::path::Path;

pub(super) fn block(key: &str, kind: BlockKind, speaker: Option<String>, text: &str) -> ScriptBlock {
    ScriptBlock {
        key: key.into(),
        kind,
        speaker,
        text: text.into(),
        ..Default::default()
    }
}

pub(super) fn accepted_scene(
    doc: &mut Aascript,
    episode: &str,
    title: &str,
    revision: u64,
    blocks: Vec<ScriptBlock>,
) -> String {
    let id = doc.add_scene(episode, title).unwrap();
    let scene = doc.scene_mut(&id).unwrap();
    scene.status = SceneStatus::Accepted;
    scene.accepted = Some(ScriptDraft {
        revision,
        blocks,
        ..Default::default()
    });
    id
}

pub(super) fn source_document() -> Aascript {
    let mut doc = Aascript::new("导入测试剧本", InputKind::Idea);
    let lin = doc.add_character("林夏");
    let zhou = doc.add_character("周沉");
    let episode = doc.add_episode("第一集").unwrap();
    accepted_scene(
        &mut doc,
        &episode,
        "雨夜来客",
        1,
        vec![
            block("d1", BlockKind::Dialogue, Some(lin), "你昨晚去了哪里？"),
            block("n1", BlockKind::Narration, None, "雨声掩盖了回答。"),
        ],
    );
    accepted_scene(
        &mut doc,
        &episode,
        "仓库对峙",
        1,
        vec![block(
            "d2",
            BlockKind::Dialogue,
            Some(zhou),
            "档案不在这里。",
        )],
    );
    doc.sync_script_index();
    doc.validate().unwrap();
    doc
}

pub(super) fn save_source(path: &Path, doc: &Aascript) -> String {
    screenplay_core::package::write(path, doc, true).unwrap();
    screenplay_core::sha256_file(path).unwrap()
}

pub(super) fn project(dir: &Path) -> (Document, std::path::PathBuf) {
    let path = dir.join("测试 工程.aaproj");
    editor::create(&path).unwrap();
    let mut doc = Document::open(&path).unwrap();
    doc.p["meta"]["name"] = json!("测试 工程");
    doc.p["episodes"] = json!([]);
    doc.p["actors"] = json!([
        {
            "id": "a1",
            "name": "林夏",
            "models": [
                {"id": "model1", "name": "一阶段", "characterId": "template1"},
                {"id": "model2", "name": "二阶段", "characterId": "template2"}
            ],
            "voice": {"aaService": "api:cloud", "aaVoice": "tide"}
        },
        {"id": "a2", "name": "周沉", "models": [], "voice": {}}
    ]);
    doc.save().unwrap();
    doc.undo.clear();
    doc.redo.clear();
    (doc, path)
}

fn bind_actors(options: &mut screenplay::ImportOptions, source: &screenplay::LoadedSource) {
    let characters = &source.document.entities.characters;
    for (index, actor) in ["a1", "a2"].into_iter().enumerate() {
        if let Some(character) = characters.get(index) {
            options
                .actors
                .insert(character.id.clone(), Some(actor.to_owned()));
        }
    }
}

pub(super) fn first_plan(
    doc: &Document,
    source: &screenplay::LoadedSource,
    bind: bool,
) -> (screenplay::ImportOptions, PreparedImport) {
    let snapshot = doc.screenplay_snapshot();
    let mut options = screenplay::default_options(&snapshot.project, source).unwrap();
    if bind {
        bind_actors(&mut options, source);
    }
    let plan = screenplay::prepare(&snapshot, source, &options).unwrap();
    (options, plan)
}

pub(super) fn apply(doc: &mut Document, plan: &PreparedImport) {
    doc.commit_screenplay_import(
        &plan.project_path,
        &plan.project_hash,
        &plan.project_base_hash,
        plan.candidate.clone(),
    )
    .unwrap();
}

#[test]
fn accepted_scenes_import_idempotent_reopen_and_undo_redo() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let source_path = dir.path().join("剧本 设计.aascript");
    let source_doc = source_document();
    let source_hash = save_source(&source_path, &source_doc);
    let (mut doc, project_path) = project(dir.path());
    let before = doc.p.clone();
    let source = screenplay::load_source(&source_path)?;
    let (_, plan) = first_plan(&doc, &source, true);
    assert!(plan.can_apply, "{plan:#?}");
    assert_eq!(plan.new_scenes, 2);
    assert_eq!(plan.conflict_scenes, 0);
    assert_eq!(plan.accepted_scenes, 2);
    apply(&mut doc, &plan);
    assert_eq!(doc.undo.len(), 1);
    assert_eq!(doc.p["episodes"].as_array().unwrap().len(), 1);
    let episode = &doc.p["episodes"][0];
    assert_eq!(episode["name"], "第一集");
    let scenes = episode["scenes"].as_array().unwrap();
    assert_eq!(scenes.len(), 2);
    assert_eq!(scenes[0]["title"], "雨夜来客");
    let blocks = scenes[0]["script"].as_array().unwrap();
    assert_eq!(blocks[0]["text"], "你昨晚去了哪里？");
    assert_eq!(blocks[0]["actorId"], "a1");
    assert_eq!(blocks[1]["type"], "narration");
    assert!(blocks[1]["actorId"].is_null());
    assert!(scenes[0]["setup"]["objects"].as_array().unwrap().is_empty());
    assert!(blocks.iter().all(|block| block["actions"].as_array().unwrap().is_empty()));
    let doc_id = source.document_id().to_owned();
    let characters = &source.document.entities.characters;
    assert_eq!(
        doc.p["screenplayImport"]["documents"][&doc_id]["characters"]
            [characters[0].id.as_str()],
        "a1"
    );
    assert_eq!(doc.p["screenplayImport"]["version"], 1);

    // Re-import after the project is saved and reopened is a true no-op.
    let reopened = Document::open(&project_path)?;
    let (_, repeated) = first_plan(&reopened, &source, false);
    assert!(!repeated.can_apply, "{repeated:#?}");
    assert_eq!(repeated.new_scenes, 0);
    assert_eq!(repeated.updated_scenes, 0);
    assert_eq!(repeated.mapping_changes, 0);
    let undo = doc.undo.len();
    assert!(
        doc.commit_screenplay_import(
            &repeated.project_path,
            &repeated.project_hash,
            &repeated.project_base_hash,
            repeated.candidate,
        )
        .is_err()
    );
    assert_eq!(doc.undo.len(), undo);

    // Same version on the same project also produces zero history.
    let (_, again) = first_plan(&doc, &source, false);
    assert!(!again.can_apply);
    assert_eq!(again.mapping_changes, 0);

    // One undo removes the entire import; redo restores it.
    let imported = doc.p.clone();
    doc.history(false)?;
    assert_eq!(doc.p, before);
    assert!(doc.p.get("screenplayImport").is_none());
    doc.history(true)?;
    assert_eq!(doc.p, imported);
    assert_eq!(
        doc.p["screenplayImport"]["documents"][&doc_id]["scenes"]
            .as_object()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(screenplay_core::sha256_file(&source_path)?, source_hash);
    Ok(())
}

#[test]
fn source_file_can_be_read_while_workbench_holds_its_write_lock() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("剧本 锁.aascript");
    let source = source_document();
    let hash = save_source(&path, &source);
    let lock = ScriptSession::open(&path)?;
    let loaded = screenplay::load_source(&path)?;
    assert_eq!(loaded.file_hash, hash);
    assert_eq!(loaded.document_id(), source.header().id);
    drop(lock);
    assert_eq!(screenplay_core::sha256_file(&path)?, hash);
    Ok(())
}

#[test]
fn stale_unaccepted_and_visual_only_scenes_are_skipped() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut source = source_document();
    let episode = source.header().episodes[0].id.clone();
    let first_character = source.entities.characters[0].id.clone();
    let stale = accepted_scene(
        &mut source,
        &episode,
        "过期场",
        1,
        vec![block("old", BlockKind::Dialogue, Some(first_character), "旧台词")],
    );
    source.scene_mut(&stale).unwrap().stale = true;
    let draft = source.add_scene(&episode, "未采纳场").unwrap();
    source.scene_mut(&draft).unwrap().draft = Some(ScriptDraft {
        revision: 2,
        blocks: vec![block("draft", BlockKind::Narration, None, "草稿")],
        ..Default::default()
    });
    let visual = accepted_scene(
        &mut source,
        &episode,
        "只有画面提示",
        1,
        vec![block("v1", BlockKind::VisualNote, None, "镜头推近")],
    );
    source.sync_script_index();
    source.validate()?;
    let path = dir.path().join("跳过.aascript");
    save_source(&path, &source);
    let (mut doc, _) = project(dir.path());
    let loaded = screenplay::load_source(&path)?;
    let (_, plan) = first_plan(&doc, &loaded, false);
    assert!(plan.can_apply, "{plan:#?}");
    assert_eq!(plan.accepted_scenes, 4);
    assert_eq!(plan.new_scenes, 2);
    assert_eq!(plan.skipped_scenes, 1);
    assert!(
        plan.scenes
            .iter()
            .find(|scene| scene.source_scene_id == stale)
            .is_some_and(|scene| !scene.selectable && scene.skip_reason.is_some())
    );
    assert!(
        plan.scenes
            .iter()
            .find(|scene| scene.source_scene_id == draft)
            .is_some_and(|scene| !scene.selectable && scene.skip_reason.is_some())
    );
    assert!(
        plan.scenes
            .iter()
            .find(|scene| scene.source_scene_id == visual)
            .is_some_and(|scene| {
                scene.visual_notes == 1
                    && scene.selected
                    && scene.status == ScenePrecheck::Skip
            })
    );
    apply(&mut doc, &plan);
    let imported_episode = doc.p["episodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|episode| episode["name"] == "第一集")
        .unwrap();
    assert_eq!(imported_episode["scenes"].as_array().unwrap().len(), 2);
    Ok(())
}

fn imported_episode(doc: &Document) -> &V {
    doc.p["episodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|episode| episode["name"] == "第一集")
        .expect("imported episode")
}

#[test]
fn uncast_dialogue_stays_unbound_and_does_not_guess_by_name() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let source_path = dir.path().join("未选角.aascript");
    let source_doc = source_document();
    save_source(&source_path, &source_doc);
    let (mut doc, _) = project(dir.path());
    let actors_before = doc.p["actors"].clone();
    let source = screenplay::load_source(&source_path)?;
    let (_, plan) = first_plan(&doc, &source, false);
    assert!(plan.can_apply, "{plan:#?}");
    assert!(
        plan.actors
            .iter()
            .all(|actor| actor.project_actor_id.is_none() && !actor.same_name.is_empty())
    );
    assert!(
        plan.issues
            .iter()
            .any(|issue| issue.category == "人物映射" && issue.summary.contains("未选角"))
    );
    apply(&mut doc, &plan);
    let scenes = imported_episode(&doc)["scenes"].as_array().unwrap();
    let blocks = scenes[0]["script"].as_array().unwrap();
    assert!(blocks[0].get("actorId").is_none());
    assert_eq!(blocks[0]["instanceId"], "");
    assert_eq!(doc.p["actors"], actors_before);
    Ok(())
}

#[test]
fn model_and_voice_bindings_are_reported_but_never_changed() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let source_path = dir.path().join("多模型.aascript");
    let source_doc = source_document();
    save_source(&source_path, &source_doc);
    let (mut doc, _) = project(dir.path());
    let actors_before = doc.p["actors"].clone();
    let source = screenplay::load_source(&source_path)?;
    let (_, plan) = first_plan(&doc, &source, true);
    let lin = plan
        .actors
        .iter()
        .find(|actor| actor.source_name == "林夏")
        .unwrap();
    assert_eq!(lin.models, vec!["一阶段", "二阶段"]);
    assert!(lin.voice.contains("api:cloud"));
    assert!(lin.voice.contains("tide"));
    assert!(
        plan.issues
            .iter()
            .any(|issue| issue.category == "舞台实例" && issue.summary.contains("新场没有舞台实例"))
    );
    apply(&mut doc, &plan);
    assert_eq!(doc.p["actors"], actors_before);
    Ok(())
}

#[test]
fn update_invalidates_only_affected_synthesis_and_preserves_manual_data() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let source_path = dir.path().join("配音失效.aascript");
    let mut source = source_document();
    let scene_id = source.header().episodes[0].scenes[0].id.clone();
    let lin = source.entities.characters[0].id.clone();
    source
        .scene_mut(&scene_id)
        .unwrap()
        .accepted
        .as_mut()
        .unwrap()
        .blocks
        .push(block("d3", BlockKind::Dialogue, Some(lin), "还有一份副本。"));
    source.sync_script_index();
    source.validate()?;
    save_source(&source_path, &source);
    let (mut doc, project_path) = project(dir.path());
    let loaded = screenplay::load_source(&source_path)?;
    let (_, plan) = first_plan(&doc, &loaded, true);
    apply(&mut doc, &plan);
    for name in ["old-line.mp3", "old-narrative.mp3", "old-second.mp3"] {
        std::fs::write(doc.root().join(name), b"old synthesized media")?;
    }
    {
        let scene = &mut doc.p["episodes"][0]["scenes"][0];
        scene["setup"]["objects"] =
            json!([{"id": "stage-a1", "type": "composite", "extraInfo": {"actorId": "a1"}}]);
        let blocks = scene["script"].as_array_mut().unwrap();
        blocks[0]["instanceId"] = json!("stage-a1");
        blocks[0]["ttsConfig"] = json!({
            "audioPath": "old-line.mp3",
            "duration": 900,
            "aaLipKeys": [[0, "rest"], [200, "open"]],
            "aaLipThreshold": 0.08,
            "aaLipHold": 2,
            "voiceId": "voice-old",
            "aaApiModel": "old-model",
            "aaLocalModel": "old-local",
            "aaPerformance": {"id": "old-perf", "audioPath": "old-line.mp3", "keys": [[0, 0]]},
            "futureTtsField": "keep"
        });
        blocks[0]["actions"] = json!([
            {"id": "act1", "type": "set_transform", "category": "point", "target": "stage-a1",
             "slotIndex": 0, "slotSpan": 1, "easing": "linear", "params": {"x": 1},
             "keyframes": [{"time": 0, "value": 0}, {"time": 500, "value": 1}]}
        ]);
        blocks[0]["futureBlockField"] = json!({"keep": true});
        blocks[1]["ttsConfig"] = json!({"audioPath": "old-narrative.mp3", "duration": 700, "future": "keep"});
        blocks[2]["instanceId"] = json!("stage-a1");
        blocks[2]["aaSubtitleCues"] = json!([{"text": "手工字幕", "startMs": 0, "endMs": 500}]);
        blocks[2]["ttsConfig"] = json!({"audioPath": "old-second.mp3", "duration": 600});
    }
    doc.save()?;
    doc.undo.clear();
    doc.redo.clear();
    {
        let scene = source.scene_mut(&scene_id).unwrap();
        let accepted = scene.accepted.as_mut().unwrap();
        accepted.revision = 2;
        accepted.blocks.iter_mut().find(|b| b.key == "d1").unwrap().text = "修订后的台词".into();
        accepted.blocks.iter_mut().find(|b| b.key == "d3").unwrap().text = "修订后的副本台词".into();
    }
    source.sync_script_index();
    source.validate()?;
    save_source(&source_path, &source);

    let loaded = screenplay::load_source(&source_path)?;
    let (_, plan) = first_plan(&doc, &loaded, false);
    assert!(plan.can_apply, "{plan:#?}");
    assert_eq!(plan.updated_scenes, 1);
    assert_eq!(plan.unchanged_scenes, 1);
    assert!(plan.issues.iter().any(|issue| issue.category == "配音"));
    assert!(plan.issues.iter().any(|issue| issue.category == "口型"));
    assert!(plan.issues.iter().any(|issue| issue.category == "字幕"));
    assert!(
        plan.issues
            .iter()
            .any(|issue| issue.category == "字幕" && issue.summary.contains("手工字幕"))
    );
    assert!(
        plan.issues
            .iter()
            .any(|issue| issue.category == "字幕" && issue.summary.contains("自动字幕"))
    );
    apply(&mut doc, &plan);
    let reopened = Document::open(&project_path)?;
    let scene = &reopened.p["episodes"][0]["scenes"][0];
    let blocks = scene["script"].as_array().unwrap();
    assert_eq!(blocks[0]["text"], "修订后的台词");
    assert_eq!(blocks[0]["instanceId"], "stage-a1");
    assert_eq!(blocks[0]["actions"][0]["id"], "act1");
    assert_eq!(blocks[0]["actions"][0]["keyframes"][1]["value"], 1);
    assert_eq!(blocks[0]["futureBlockField"]["keep"], true);
    let tts = blocks[0]["ttsConfig"].as_object().unwrap();
    assert_eq!(tts["futureTtsField"], "keep");
    for generated in [
        "audioPath", "aaLipKeys", "duration", "aaLipThreshold", "aaLipHold", "aaPerformance",
        "voiceId", "aaApiModel", "aaLocalModel",
    ] {
        assert!(!tts.contains_key(generated), "{generated} should be invalidated");
    }
    assert_eq!(blocks[1]["text"], "雨声掩盖了回答。");
    assert_eq!(blocks[1]["ttsConfig"]["audioPath"], "old-narrative.mp3");
    assert_eq!(blocks[1]["ttsConfig"]["duration"], 700);
    assert_eq!(blocks[2]["aaSubtitleCues"][0]["text"], "手工字幕");
    assert_eq!(blocks[2]["text"], "修订后的副本台词");
    assert!(blocks[2]["ttsConfig"].get("audioPath").is_none());
    for name in ["old-line.mp3", "old-narrative.mp3", "old-second.mp3"] {
        assert!(doc.root().join(name).exists(), "{name} should remain on disk");
    }
    Ok(())
}

#[test]
fn manual_project_edits_are_preserved_and_conflicts_block_new_versions() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let source_path = dir.path().join("人工修改.aascript");
    let mut source = source_document();
    save_source(&source_path, &source);
    let (mut doc, _) = project(dir.path());
    let loaded = screenplay::load_source(&source_path)?;
    let (_, plan) = first_plan(&doc, &loaded, true);
    apply(&mut doc, &plan);
    {
        let scene = &mut doc.p["episodes"][0]["scenes"][0];
        let blocks = scene["script"].as_array_mut().unwrap();
        blocks[0]["text"] = json!("工程里手工修改的台词");
    }
    doc.save()?;
    doc.undo.clear();
    doc.redo.clear();

    // Source unchanged: the manual project text is kept and not baselined.
    let (_, quiet) = first_plan(&doc, &loaded, false);
    assert_eq!(quiet.conflict_scenes, 0);
    assert!(!quiet.can_apply);
    assert!(
        quiet
            .issues
            .iter()
            .any(|issue| issue.category == "人工修改" && issue.severity == IssueSeverity::Warning)
    );
    assert_eq!(
        doc.p["episodes"][0]["scenes"][0]["script"][0]["text"],
        "工程里手工修改的台词"
    );

    // Newer source requests the same block: neither side is silently overwritten.
    let scene_id = source.header().episodes[0].scenes[0].id.clone();
    {
        let accepted = source.scene_mut(&scene_id).unwrap().accepted.as_mut().unwrap();
        accepted.revision = 2;
        accepted.blocks.iter_mut().find(|b| b.key == "d1").unwrap().text = "新版设计台词".into();
    }
    source.sync_script_index();
    source.validate()?;
    save_source(&source_path, &source);
    let loaded = screenplay::load_source(&source_path)?;
    let (_, plan) = first_plan(&doc, &loaded, false);
    assert!(!plan.can_apply);
    assert_eq!(plan.conflict_scenes, 1);
    assert!(
        plan.issues
            .iter()
            .any(|issue| issue.category == "人工修改" && issue.severity == IssueSeverity::Blocking)
    );
    assert_eq!(
        doc.p["episodes"][0]["scenes"][0]["script"][0]["text"],
        "工程里手工修改的台词"
    );
    Ok(())
}

#[test]
fn source_version_fork_rollback_and_changed_preview_are_rejected() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let source_path = dir.path().join("版本分叉.aascript");
    let mut source = source_document();
    save_source(&source_path, &source);
    let (mut doc, _) = project(dir.path());
    let loaded = screenplay::load_source(&source_path)?;
    let (_, plan) = first_plan(&doc, &loaded, true);
    apply(&mut doc, &plan);
    let scene_id = source.header().episodes[0].scenes[0].id.clone();

    // Same revision, different accepted content.
    {
        let accepted = source.scene_mut(&scene_id).unwrap().accepted.as_mut().unwrap();
        accepted.blocks.iter_mut().find(|b| b.key == "d1").unwrap().text = "同版本但不同的文本".into();
    }
    source.sync_script_index();
    source.validate()?;
    save_source(&source_path, &source);
    let fork = screenplay::load_source(&source_path)?;
    let (_, fork_plan) = first_plan(&doc, &fork, false);
    assert!(!fork_plan.can_apply);
    assert_eq!(fork_plan.conflict_scenes, 1);
    assert!(
        fork_plan
            .issues
            .iter()
            .any(|issue| issue.category == "来源版本" && issue.summary.contains("同版本"))
    );

    // A legitimate new revision is accepted.
    {
        let accepted = source.scene_mut(&scene_id).unwrap().accepted.as_mut().unwrap();
        accepted.revision = 2;
        accepted.blocks.iter_mut().find(|b| b.key == "d1").unwrap().text = "第二版台词".into();
    }
    source.sync_script_index();
    source.validate()?;
    save_source(&source_path, &source);
    let newer = screenplay::load_source(&source_path)?;
    let (_, new_plan) = first_plan(&doc, &newer, false);
    assert!(new_plan.can_apply, "{new_plan:#?}");
    apply(&mut doc, &new_plan);

    // Preview detects the source file changing before confirmation.
    let preview = first_plan(&doc, &newer, false).1;
    assert!(!preview.can_apply);
    {
        let accepted = source.scene_mut(&scene_id).unwrap().accepted.as_mut().unwrap();
        accepted.revision = 3;
        accepted.blocks.iter_mut().find(|b| b.key == "d1").unwrap().text = "第三版台词".into();
    }
    source.sync_script_index();
    source.validate()?;
    save_source(&source_path, &source);
    assert!(screenplay::verify_source_unchanged(&preview).is_err());

    // A later attempt to import a lower accepted revision is blocked.
    {
        let accepted = source.scene_mut(&scene_id).unwrap().accepted.as_mut().unwrap();
        accepted.revision = 1;
        accepted.blocks.iter_mut().find(|b| b.key == "d1").unwrap().text = "回退台词".into();
    }
    source.sync_script_index();
    source.validate()?;
    save_source(&source_path, &source);
    let old = screenplay::load_source(&source_path)?;
    let (_, rollback) = first_plan(&doc, &old, false);
    assert!(!rollback.can_apply);
    assert!(
        rollback
            .issues
            .iter()
            .any(|issue| issue.category == "来源版本" && issue.summary.contains("回退"))
    );
    Ok(())
}

#[test]
fn confirm_rechecks_current_memory_and_external_project_state() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let source_path = dir.path().join("工程变化.aascript");
    let source_doc = source_document();
    save_source(&source_path, &source_doc);
    let (mut doc, project_path) = project(dir.path());
    let source = screenplay::load_source(&source_path)?;

    // In-memory change after preview.
    let (_, plan) = first_plan(&doc, &source, true);
    let before = doc.p.clone();
    let undo = doc.undo.len();
    doc.p["meta"]["name"] = json!("预览后改名");
    assert!(
        doc.commit_screenplay_import(
            &plan.project_path,
            &plan.project_hash,
            &plan.project_base_hash,
            plan.candidate.clone(),
        )
        .is_err()
    );
    assert_eq!(doc.undo.len(), undo);
    doc.p = before;

    // External write after preview, while this document still matches the plan.
    let (_, plan) = first_plan(&doc, &source, true);
    let mut other = Document::open(&project_path)?;
    other.p["meta"]["name"] = json!("外部写入");
    other.save()?;
    let before_file = std::fs::read(&project_path)?;
    let undo = doc.undo.len();
    assert!(
        doc.commit_screenplay_import(
            &plan.project_path,
            &plan.project_hash,
            &plan.project_base_hash,
            plan.candidate.clone(),
        )
        .is_err()
    );
    assert_eq!(doc.undo.len(), undo);
    assert_eq!(std::fs::read(&project_path)?, before_file);
    Ok(())
}

#[test]
fn invalid_candidate_is_rejected_before_any_file_or_history_change() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let source_path = dir.path().join("候选校验.aascript");
    let source_doc = source_document();
    save_source(&source_path, &source_doc);
    let (mut doc, project_path) = project(dir.path());
    let source = screenplay::load_source(&source_path)?;
    let (_, plan) = first_plan(&doc, &source, true);
    let before_file = std::fs::read(&project_path)?;
    let before = doc.p.clone();
    let undo = doc.undo.len();
    let mut candidate = plan.candidate;
    candidate["episodes"][0]["scenes"][0]["script"] = json!("not an array");
    assert!(
        doc.commit_screenplay_import(
            &plan.project_path,
            &plan.project_hash,
            &plan.project_base_hash,
            candidate,
        )
        .is_err()
    );
    assert_eq!(doc.p, before);
    assert_eq!(doc.undo.len(), undo);
    assert_eq!(std::fs::read(&project_path)?, before_file);
    Ok(())
}

#[test]
fn cross_episode_import_maps_each_source_episode_independently() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let source_path = dir.path().join("跨分集.aascript");
    let mut source = source_document();
    let lin = source.entities.characters[0].id.clone();
    let second = source.add_episode("第二集").unwrap();
    accepted_scene(
        &mut source,
        &second,
        "第二集第一场",
        1,
        vec![block("d4", BlockKind::Dialogue, Some(lin), "第二集台词")],
    );
    source.sync_script_index();
    source.validate()?;
    save_source(&source_path, &source);
    let (mut doc, _) = project(dir.path());
    let loaded = screenplay::load_source(&source_path)?;
    let (_, plan) = first_plan(&doc, &loaded, true);
    assert!(plan.can_apply, "{plan:#?}");
    assert_eq!(plan.new_scenes, 3);
    assert_eq!(plan.episodes.len(), 2);
    apply(&mut doc, &plan);
    let episodes = doc.p["episodes"].as_array().unwrap();
    assert_eq!(episodes.len(), 2);
    assert_eq!(episodes[0]["name"], "第一集");
    assert_eq!(episodes[1]["name"], "第二集");
    assert_eq!(episodes[0]["scenes"].as_array().unwrap().len(), 2);
    assert_eq!(episodes[1]["scenes"].as_array().unwrap().len(), 1);
    let mapping = &doc.p["screenplayImport"]["documents"][loaded.document_id()];
    assert_eq!(mapping["episodes"].as_object().unwrap().len(), 2);
    Ok(())
}

#[test]
fn copied_source_uses_the_same_mapping_while_a_new_document_does_not() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let source_path = dir.path().join("来源甲.aascript");
    let source_doc = source_document();
    save_source(&source_path, &source_doc);
    let (mut doc, _) = project(dir.path());
    let loaded = screenplay::load_source(&source_path)?;
    let (_, plan) = first_plan(&doc, &loaded, true);
    apply(&mut doc, &plan);

    let copy_path = dir.path().join("来源甲 副本.aascript");
    std::fs::copy(&source_path, &copy_path)?;
    let copied = screenplay::load_source(&copy_path)?;
    let (_, copied_plan) = first_plan(&doc, &copied, false);
    assert!(!copied_plan.can_apply);
    assert_eq!(copied_plan.mapping_changes, 0);
    assert_eq!(copied_plan.new_scenes, 0);

    let other_path = dir.path().join("来源乙.aascript");
    let other_doc = source_document();
    save_source(&other_path, &other_doc);
    let other = screenplay::load_source(&other_path)?;
    assert_ne!(other.document_id(), loaded.document_id());
    let (_, other_plan) = first_plan(&doc, &other, false);
    assert_eq!(other_plan.new_scenes, 2);
    assert_eq!(other_plan.episodes[0].target, EpisodeTarget::New);
    assert!(
        other_plan
            .issues
            .iter()
            .all(|issue| issue.category != "工程映射")
    );
    Ok(())
}

#[test]
fn missing_actor_mapping_target_blocks_only_the_affected_scene() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let source_path = dir.path().join("人物缺失.aascript");
    let source_doc = source_document();
    save_source(&source_path, &source_doc);
    let (mut doc, _) = project(dir.path());
    let loaded = screenplay::load_source(&source_path)?;
    let (_, plan) = first_plan(&doc, &loaded, true);
    apply(&mut doc, &plan);
    doc.p["actors"]
        .as_array_mut()
        .unwrap()
        .retain(|actor| actor["id"] != "a2");
    doc.save()?;
    let (_, plan) = first_plan(&doc, &loaded, false);
    assert!(!plan.can_apply);
    assert_eq!(plan.conflict_scenes, 1);
    assert!(
        plan.actors
            .iter()
            .any(|actor| actor.source_name == "周沉" && actor.missing)
    );
    assert!(
        plan.issues
            .iter()
            .any(|issue| issue.category == "人物映射" && issue.severity == IssueSeverity::Blocking)
    );
    Ok(())
}

#[test]
fn single_undo_keeps_unsaved_pre_import_edits_and_redo_restores_import() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let source_path = dir.path().join("未保存修改.aascript");
    let source_doc = source_document();
    save_source(&source_path, &source_doc);
    let (mut doc, _) = project(dir.path());
    doc.p["meta"]["name"] = json!("未保存的预导入工程名");
    let before = doc.p.clone();
    let source = screenplay::load_source(&source_path)?;
    let (_, plan) = first_plan(&doc, &source, true);
    assert!(plan.can_apply, "{plan:#?}");
    assert_eq!(doc.undo.len(), 0);
    apply(&mut doc, &plan);
    assert_eq!(doc.undo.len(), 1);
    assert_eq!(doc.p["meta"]["name"], "未保存的预导入工程名");
    assert!(doc.p.get("screenplayImport").is_some());
    doc.history(false)?;
    assert_eq!(doc.p, before);
    assert!(doc.p.get("screenplayImport").is_none());
    doc.history(true)?;
    assert_eq!(doc.p["meta"]["name"], "未保存的预导入工程名");
    assert!(doc.p.get("screenplayImport").is_some());
    Ok(())
}

#[test]
fn manual_project_text_is_kept_while_other_blocks_update() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let source_path = dir.path().join("局部人工修改.aascript");
    let mut source = source_document();
    save_source(&source_path, &source);
    let (mut doc, project_path) = project(dir.path());
    let loaded = screenplay::load_source(&source_path)?;
    let (_, plan) = first_plan(&doc, &loaded, true);
    apply(&mut doc, &plan);
    {
        let scene = &mut doc.p["episodes"][0]["scenes"][0];
        scene["script"][0]["text"] = json!("工程手工修改的第一句");
    }
    doc.save()?;
    doc.undo.clear();
    doc.redo.clear();
    let scene_id = source.header().episodes[0].scenes[0].id.clone();
    {
        let accepted = source.scene_mut(&scene_id).unwrap().accepted.as_mut().unwrap();
        accepted.revision = 2;
        accepted.blocks.iter_mut().find(|b| b.key == "n1").unwrap().text =
            "第二版旁白：雨声更大了。".into();
    }
    source.sync_script_index();
    source.validate()?;
    save_source(&source_path, &source);
    let loaded = screenplay::load_source(&source_path)?;
    let (_, plan) = first_plan(&doc, &loaded, false);
    assert!(plan.can_apply, "{plan:#?}");
    assert_eq!(plan.conflict_scenes, 0);
    assert!(
        plan.issues
            .iter()
            .any(|issue| issue.category == "人工修改" && issue.severity == IssueSeverity::Warning)
    );
    apply(&mut doc, &plan);
    let reopened = Document::open(&project_path)?;
    let blocks = reopened.p["episodes"][0]["scenes"][0]["script"]
        .as_array()
        .unwrap();
    assert_eq!(blocks[0]["text"], "工程手工修改的第一句");
    assert_eq!(blocks[1]["text"], "第二版旁白：雨声更大了。");
    Ok(())
}

#[test]
fn stage_instance_guessing_is_avoided_and_existing_binding_is_preserved() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let source_path = dir.path().join("多实例.aascript");
    let mut source = source_document();
    save_source(&source_path, &source);
    let (mut doc, project_path) = project(dir.path());
    let loaded = screenplay::load_source(&source_path)?;
    let (_, plan) = first_plan(&doc, &loaded, true);
    apply(&mut doc, &plan);
    {
        let scene = &mut doc.p["episodes"][0]["scenes"][0];
        scene["setup"]["objects"] = json!([
            {"id": "stage-a1", "type": "composite", "extraInfo": {"actorId": "a1"}},
            {"id": "stage-a1b", "type": "composite", "extraInfo": {"actorId": "a1"}}
        ]);
        scene["script"][0]["instanceId"] = json!("stage-a1");
    }
    doc.save()?;
    doc.undo.clear();
    doc.redo.clear();
    let scene_id = source.header().episodes[0].scenes[0].id.clone();
    let lin = source.entities.characters[0].id.clone();
    {
        let accepted = source.scene_mut(&scene_id).unwrap().accepted.as_mut().unwrap();
        accepted.revision = 2;
        accepted.blocks.push(block(
            "d3",
            BlockKind::Dialogue,
            Some(lin),
            "还有一份副本。",
        ));
    }
    source.sync_script_index();
    source.validate()?;
    save_source(&source_path, &source);
    let loaded = screenplay::load_source(&source_path)?;
    let (_, plan) = first_plan(&doc, &loaded, false);
    assert!(plan.can_apply, "{plan:#?}");
    assert!(
        plan.issues
            .iter()
            .any(|issue| issue.category == "舞台实例" && issue.summary.contains("多个"))
    );
    apply(&mut doc, &plan);
    let reopened = Document::open(&project_path)?;
    let scene = &reopened.p["episodes"][0]["scenes"][0];
    assert_eq!(scene["setup"]["objects"].as_array().unwrap().len(), 2);
    let blocks = scene["script"].as_array().unwrap();
    assert_eq!(blocks[0]["instanceId"], "stage-a1");
    let added = blocks
        .iter()
        .find(|block| block["text"] == "还有一份副本。")
        .unwrap();
    assert_eq!(added["actorId"], "a1");
    assert_eq!(added["instanceId"], "");
    Ok(())
}

#[test]
fn source_deletions_and_reordering_are_blocking_risks() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let source_path = dir.path().join("删除重排.aascript");
    let mut source = source_document();
    save_source(&source_path, &source);
    let (mut doc, _) = project(dir.path());
    let loaded = screenplay::load_source(&source_path)?;
    let (_, plan) = first_plan(&doc, &loaded, true);
    apply(&mut doc, &plan);
    let scene_id = source.header().episodes[0].scenes[0].id.clone();
    let original = source
        .scene_mut(&scene_id)
        .unwrap()
        .accepted
        .as_ref()
        .unwrap()
        .blocks
        .clone();
    {
        let accepted = source.scene_mut(&scene_id).unwrap().accepted.as_mut().unwrap();
        accepted.revision = 2;
        accepted.blocks.retain(|block| block.key != "d1");
    }
    source.sync_script_index();
    source.validate()?;
    save_source(&source_path, &source);
    let loaded = screenplay::load_source(&source_path)?;
    let (_, deletion) = first_plan(&doc, &loaded, false);
    assert!(!deletion.can_apply);
    assert_eq!(deletion.conflict_scenes, 1);
    assert!(
        deletion
            .issues
            .iter()
            .any(|issue| issue.category == "删除风险" && issue.severity == IssueSeverity::Blocking)
    );
    {
        let accepted = source.scene_mut(&scene_id).unwrap().accepted.as_mut().unwrap();
        accepted.revision = 3;
        accepted.blocks = original;
        accepted.blocks.swap(0, 1);
    }
    source.sync_script_index();
    source.validate()?;
    save_source(&source_path, &source);
    let loaded = screenplay::load_source(&source_path)?;
    let (_, reordered) = first_plan(&doc, &loaded, false);
    assert!(!reordered.can_apply);
    assert_eq!(reordered.conflict_scenes, 1);
    assert!(
        reordered
            .issues
            .iter()
            .any(|issue| issue.category == "块顺序" && issue.severity == IssueSeverity::Blocking)
    );
    Ok(())
}

#[test]
fn design_character_and_scene_renames_update_by_stable_id() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let source_path = dir.path().join("改名.aascript");
    let mut source = source_document();
    save_source(&source_path, &source);
    let (mut doc, project_path) = project(dir.path());
    let loaded = screenplay::load_source(&source_path)?;
    let (_, plan) = first_plan(&doc, &loaded, true);
    apply(&mut doc, &plan);
    let scene_id = source.header().episodes[0].scenes[0].id.clone();
    source.entities.characters[0].name = "林夏改".into();
    source.scene_mut(&scene_id).unwrap().title = "雨夜来客 · 改名".into();
    source.sync_script_index();
    source.validate()?;
    save_source(&source_path, &source);
    let loaded = screenplay::load_source(&source_path)?;
    let (_, plan) = first_plan(&doc, &loaded, false);
    assert!(plan.can_apply, "{plan:#?}");
    assert_eq!(plan.new_scenes, 0);
    assert_eq!(plan.updated_scenes, 1);
    assert!(plan.actors.iter().any(|actor| actor.source_name == "林夏改"));
    apply(&mut doc, &plan);
    let reopened = Document::open(&project_path)?;
    assert_eq!(reopened.p["episodes"][0]["scenes"][0]["title"], "雨夜来客 · 改名");
    assert_eq!(reopened.p["episodes"][0]["scenes"].as_array().unwrap().len(), 2);
    assert_eq!(reopened.p["episodes"][0]["scenes"][1]["title"], "仓库对峙");
    Ok(())
}

#[test]
fn full_share_preserves_import_identity_without_embedding_the_script() -> anyhow::Result<()> {
    use crate::project::share;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("私有设计稿.aascript");
    save_source(&path, &source_document());
    let source = screenplay::load_source(&path)?;
    let (mut doc, project_path) = project(dir.path());
    let (_, plan) = first_plan(&doc, &source, true);
    apply(&mut doc, &plan);
    let pack = dir.path().join("动画分享.aapack");
    share::Plan::new(&project_path, None)?.write(&pack)?;
    let archive = zip::ZipArchive::new(std::fs::File::open(&pack)?)?;
    assert!(!archive.file_names().any(|name| name.ends_with(".aascript") || name.ends_with(".open")));
    let unpacked = share::unpack(&pack, &dir.path().join("接收端"), None)?;
    let restored = Document::open(&unpacked)?;
    assert_eq!(restored.p["screenplayImport"], doc.p["screenplayImport"]);
    assert!(!restored.p.to_string().contains("私有设计稿"));
    let (_, repeat) = first_plan(&restored, &source, false);
    assert_eq!((repeat.new_scenes, repeat.updated_scenes, repeat.conflict_scenes, repeat.mapping_changes), (0, 0, 0, 0));
    assert!(!repeat.can_apply);
    Ok(())
}

const R1_FORMAL_SENTINEL: &str = "R1_FORMAL_ACCEPTED_SENTINEL_9F3A";
const R1_DRAFT_SENTINEL: &str = "R1_UNACCEPTED_DRAFT_SENTINEL_7C2B";
const R1_STALE_SENTINEL: &str = "R1_STALE_ACCEPTED_SENTINEL_4D18";
const R1_RAW_SENTINEL: &str = "R1_RAW_SOURCE_SENTINEL_1A77";
const R1_CARD_SENTINEL: &str = "R1_MATERIAL_CARD_SENTINEL_82E4";
const R1_SUMMARY_SENTINEL: &str = "R1_MULTILEVEL_SUMMARY_SENTINEL_65C0";
const R1_SQLITE_SENTINEL: &str = "R1_SQLITE_CACHE_PATH_SENTINEL_3B5D";
const R1_KEY_SENTINEL: &str = "R1_FAKE_API_KEY_PLACEHOLDER_NOT_A_SECRET";
const R1_ABS_SENTINEL: &str = "R1_ABSOLUTE_SOURCE_PATH_SENTINEL_6E90";

fn archive_contains(path: &Path, needles: &[&str]) -> anyhow::Result<Vec<String>> {
    use std::io::Read;
    let mut archive = zip::ZipArchive::new(std::fs::File::open(path)?)?;
    let mut leaked = Vec::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes)?;
        let text = String::from_utf8_lossy(&bytes);
        for needle in needles {
            if text.contains(needle) {
                leaked.push(format!("{} in {}", entry.name(), needle));
            }
        }
    }
    Ok(leaked)
}

fn indexed_import_fixture(dir: &Path) -> anyhow::Result<(Document, std::path::PathBuf, std::path::PathBuf, String, String)> {
    use screenplay_core::source_index::{
        PortableGroupSummary, PortableIndex, PortableMaterialCard, StoredQuote, TaskStatus,
        MATERIAL_PROMPT_VERSION, SUMMARY_PROMPT_VERSION, SUMMARY_PROTOCOL_VERSION,
    };
    use screenplay_core::{Aascript, InputKind};

    let mut source = Aascript::new("带 SP05 索引的导入测试", InputKind::Novel);
    let lin = source.add_character("林夏");
    let zhou = source.add_character("周沉");
    let episode = source.add_episode("第一集")?;
    let formal = accepted_scene(
        &mut source,
        &episode,
        "正式场",
        1,
        vec![
            block("formal-d", BlockKind::Dialogue, Some(lin.clone()), R1_FORMAL_SENTINEL),
            block("formal-n", BlockKind::Narration, None, "雨声压低脚步。"),
        ],
    );
    let draft = source.add_scene(&episode, "候选场")?;
    source.scene_mut(&draft).unwrap().draft = Some(ScriptDraft {
        revision: 2,
        blocks: vec![block("draft-b", BlockKind::Dialogue, Some(zhou.clone()), R1_DRAFT_SENTINEL)],
        ..Default::default()
    });
    let stale = accepted_scene(
        &mut source,
        &episode,
        "过期场",
        1,
        vec![block("stale-b", BlockKind::Dialogue, Some(zhou), R1_STALE_SENTINEL)],
    );
    source.scene_mut(&stale).unwrap().stale = true;

    let source_path = dir.join(format!("{R1_ABS_SENTINEL}.txt"));
    std::fs::write(&source_path, format!("{R1_RAW_SENTINEL}\n正文不得进入工程或分享包。"))?;
    let fingerprint = screenplay_core::fingerprint_file(&source_path)?;
    source.attach_external_source(&source_path, &fingerprint)?;
    let chapter_key = "chapter_sp05_sentinel".to_owned();
    let mut index = PortableIndex::new(1, 1_200);
    index.generation = "gen-r1-import".into();
    index.status = screenplay_core::source_index::IndexStatus::Ready;
    index.model = "mock-model".into();
    index.prompt_version = MATERIAL_PROMPT_VERSION;
    index.chapters.push(screenplay_core::source_index::PortableChapter {
        key: chapter_key.clone(),
        source_id: source.sources.materials[0].id.clone(),
        ordinal: 0,
        title: "第一章".into(),
        start: 0,
        end: 200,
        content_hash: "chapter-hash".into(),
        chunk_count: 1,
        ..Default::default()
    });
    let quote = StoredQuote {
        evidence_id: "mat_ev_sentinel".into(),
        source_id: source.sources.materials[0].id.clone(),
        chunk_id: "chapter_001_chunk_001".into(),
        start: 0,
        end: R1_RAW_SENTINEL.chars().count() as u64,
        excerpt: R1_RAW_SENTINEL.into(),
    };
    index.cards.push(PortableMaterialCard {
        id: "card_sentinel".into(),
        source_id: source.sources.materials[0].id.clone(),
        chapter_key: chapter_key.clone(),
        chunk_key: "chunk_sentinel".into(),
        content_hash: "chunk-hash".into(),
        cache_key: "cache-card-sentinel".into(),
        summary: R1_CARD_SENTINEL.into(),
        evidence: vec![quote],
        ..Default::default()
    });
    index.groups.push(PortableGroupSummary {
        id: "summary_sentinel".into(),
        source_id: "all".into(),
        member_chapters: vec![chapter_key.clone()],
        level: 1,
        summary: R1_SUMMARY_SENTINEL.into(),
        protocol_version: SUMMARY_PROTOCOL_VERSION,
        status: TaskStatus::Done,
        model: "mock-model".into(),
        prompt_version: SUMMARY_PROMPT_VERSION,
        ..Default::default()
    });
    index.extra.insert("sqliteCachePathSentinel".into(), json!(R1_SQLITE_SENTINEL));
    index.extra.insert("credentialPlaceholder".into(), json!(R1_KEY_SENTINEL));
    source.sources.index = index;
    source.sync_script_index();
    source.validate()?;
    let source_file = dir.join("带索引的私有设计稿.aascript");
    save_source(&source_file, &source);

    let (mut project, project_path) = project(dir);
    let loaded = screenplay::load_source(&source_file)?;
    let (_, plan) = first_plan(&project, &loaded, true);
    assert!(plan.can_apply, "{plan:#?}");
    assert!(
        plan.scenes
            .iter()
            .find(|scene| scene.source_scene_id == stale)
            .is_some_and(|scene| !scene.selectable)
    );
    assert!(
        plan.scenes
            .iter()
            .find(|scene| scene.source_scene_id == draft)
            .is_some_and(|scene| !scene.selectable)
    );
    apply(&mut project, &plan);
    project.save()?;
    Ok((project, project_path, source_file, formal, stale))
}

#[test]
fn indexed_screenplay_project_roundtrip() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let (project, project_path, source_file, _formal, stale) = indexed_import_fixture(dir.path())?;
    for private in [
        R1_DRAFT_SENTINEL,
        R1_STALE_SENTINEL,
        R1_RAW_SENTINEL,
        R1_CARD_SENTINEL,
        R1_SUMMARY_SENTINEL,
        R1_SQLITE_SENTINEL,
        R1_KEY_SENTINEL,
        R1_ABS_SENTINEL,
    ] {
        let leaked = archive_contains(&project_path, &[private])?;
        assert!(leaked.is_empty(), "工程保存了私有数据：{leaked:?}");
    }
    let formal = archive_contains(&project_path, &[R1_FORMAL_SENTINEL])?;
    assert!(!formal.is_empty(), "工程未保存正式采纳正文");
    // Neither the design file nor the external novel is needed to reopen.
    std::fs::remove_file(&source_file)?;
    let source_file = dir.path().join(format!("{R1_ABS_SENTINEL}.txt"));
    std::fs::remove_file(source_file)?;
    let reopened = Document::open(&project_path)?;
    assert_eq!(reopened.p["screenplayImport"], project.p["screenplayImport"]);
    let text = reopened.p.to_string();
    assert!(text.contains(R1_FORMAL_SENTINEL));
    assert!(!text.contains(R1_DRAFT_SENTINEL));
    assert!(!text.contains(R1_STALE_SENTINEL));
    assert!(!text.contains(R1_ABS_SENTINEL));
    let _ = stale;
    Ok(())
}

#[test]
fn indexed_screenplay_package_excludes_private_sources() -> anyhow::Result<()> {
    use crate::project::share;
    let dir = tempfile::tempdir()?;
    let (_project, project_path, source_file, _formal, _stale) = indexed_import_fixture(dir.path())?;
    let pack = dir.path().join("带索引工程的分享包.aapack");
    share::Plan::new(&project_path, None)?.write(&pack)?;
    let forbidden = [
        R1_DRAFT_SENTINEL,
        R1_STALE_SENTINEL,
        R1_RAW_SENTINEL,
        R1_CARD_SENTINEL,
        R1_SUMMARY_SENTINEL,
        R1_SQLITE_SENTINEL,
        R1_KEY_SENTINEL,
        R1_ABS_SENTINEL,
    ];
    // zip entries are decoded before checking: a compressed binary grep is not
    // evidence about the actual internal project XML/JSON.
    let leaked = archive_contains(&pack, &forbidden)?;
    assert!(leaked.is_empty(), "分享包解压后泄漏：{leaked:?}");
    let archive = zip::ZipArchive::new(std::fs::File::open(&pack)?)?;
    assert!(!archive.file_names().any(|name| name.ends_with(".aascript") || name.ends_with(".sqlite3")));
    std::fs::remove_file(&source_file)?;
    std::fs::remove_file(dir.path().join(format!("{R1_ABS_SENTINEL}.txt")))?;
    let unpacked = share::unpack(&pack, &dir.path().join("接收端"), None)?;
    let leaked = archive_contains(&unpacked, &forbidden)?;
    assert!(leaked.is_empty(), "重新打开的工程泄漏：{leaked:?}");
    let reopened = Document::open(&unpacked)?;
    let text = reopened.p.to_string();
    assert!(text.contains(R1_FORMAL_SENTINEL));
    assert!(text.contains("screenplayImport"));
    Ok(())
}

#[test]
#[ignore = "Set QA09_EXPORT to the two exported QA09 fixtures"]
fn qa09_import_two_accepted_episodes() -> anyhow::Result<()> {
    let root = std::path::PathBuf::from(std::env::var_os("QA09_EXPORT").expect("QA09_EXPORT"));
    let dir = tempfile::tempdir()?;
    let (mut doc, path) = project(dir.path());
    for i in 0..2 {
        let source = screenplay::load_source(&root.join(format!("ep{i}.aascript")))?;
        let (_, plan) = first_plan(&doc, &source, true);
        assert!(plan.can_apply, "{plan:#?}");
        assert_eq!((plan.accepted_scenes, plan.new_scenes), (1, 1));
        apply(&mut doc, &plan);
        doc.save()?;
        doc = Document::open(&path)?;
        assert_eq!(doc.p["episodes"].as_array().unwrap().len(), i + 1);
        let (_, repeat) = first_plan(&doc, &source, true);
        assert_eq!(
            (
                repeat.new_scenes,
                repeat.updated_scenes,
                repeat.conflict_scenes
            ),
            (0, 0, 0)
        );
    }
    Ok(())
}
