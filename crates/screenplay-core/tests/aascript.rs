use anyhow::Result;
use screenplay_core::*;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

fn rich_document() -> Aascript {
    let mut doc = Aascript::new("雨夜仓库", InputKind::Description);
    doc.header_mut().revision = 4;
    doc.header_mut().input.brief = "林夏在雨夜追查搭档周沉的身份。".into();
    doc.header_mut().input.source_refs.push("src_1".into());
    doc.header_mut().input.target = TargetSpec {
        episodes: Some(1),
        scenes: Some(3),
        audience: "悬疑观众".into(),
        notes: "第一季试播".into(),
        ..Default::default()
    };
    doc.add_constraint("保持冷峻克制的风格");
    doc.add_world_rule("仓库只有一个出入口");
    doc.add_style_rule("单条对白不超过 40 字");

    let a = doc.add_character("林夏");
    let b = doc.add_character("周沉");
    doc.character_mut(&a).unwrap().identity = "记者".into();
    doc.character_mut(&a).unwrap().description = "追查搭档身份的调查记者".into();
    doc.character_mut(&a).unwrap().arc_start = "相信搭档".into();
    doc.character_mut(&a).unwrap().arc_end = "开始怀疑".into();
    doc.character_mut(&b).unwrap().identity = "档案管理员".into();
    doc.character_mut(&a)
        .unwrap()
        .facts
        .push(Fact {
            id: "fact_1".into(),
            text: "林夏在雨夜来到仓库。".into(),
            origin: FactOrigin::Source,
            evidence: vec![EvidenceRef {
                source_id: "src_1".into(),
                start: 0,
                end: 6,
                excerpt: "林夏在雨夜".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
    doc.entities.locations.push(Location {
        id: "loc_0001".into(),
        name: "旧仓库".into(),
        description: "城郊废弃仓库".into(),
        ..Default::default()
    });
    doc.entities.organizations.push(Organization {
        id: "org_0001".into(),
        name: "城防队".into(),
        ..Default::default()
    });
    doc.entities.props.push(Prop {
        id: "prop_0001".into(),
        name: "铜钥匙".into(),
        ..Default::default()
    });

    let episode = doc.add_episode("第一集").unwrap();
    let s1 = doc.add_scene(&episode, "雨夜来客").unwrap();
    let s2 = doc.add_scene(&episode, "仓库对峙").unwrap();
    let s3 = doc.add_scene(&episode, "门后的证据").unwrap();

    let source_text = "林夏在雨夜来到仓库。周沉没有说明身份。";
    doc.sources.materials.push(SourceMaterial {
        id: "src_1".into(),
        title: "故事描述".into(),
        origin: FactOrigin::Source,
        content: Some(source_text.into()),
        external_reference: None,
        char_count: Some(source_text.chars().count() as u64),
        ..Default::default()
    });
    doc.sources.evidence.push(SourceEvidence {
        id: "evidence_1".into(),
        source_id: "src_1".into(),
        start: 0,
        end: 6,
        excerpt: "林夏在雨夜".into(),
        origin: FactOrigin::Source,
        ..Default::default()
    });
    doc.sources.cards.push(SourceCard {
        id: "card_1".into(),
        source_id: "src_1".into(),
        title: "雨夜仓库".into(),
        summary: "林夏在仓库遇见周沉".into(),
        chapter: 1,
        start: 0,
        end: source_text.chars().count() as u64,
        characters: vec![a.clone(), b.clone()],
        events: vec!["event_1".into()],
        threads: vec!["thread_1".into()],
        ..Default::default()
    });

    let relation = doc
        .add_relation(&a, &b, "trust", "怀疑", &s1)
        .unwrap();
    let relation = doc
        .relations
        .relations
        .iter_mut()
        .find(|r| r.id == relation)
        .unwrap();
    relation.valid_until = Some(s2.clone());
    relation.note = "从信任转向怀疑".into();
    relation.evidence.push(EvidenceRef {
        source_id: "src_1".into(),
        start: 0,
        end: 6,
        ..Default::default()
    });

    doc.plot.events.push(Event {
        id: "event_1".into(),
        scene_id: Some(s1.clone()),
        participants: vec![a.clone(), b.clone()],
        reason: "林夏追问周沉昨夜去向".into(),
        consequence: "周沉回避，林夏开始怀疑".into(),
        importance: 5,
        status: EventStatus::Kept,
        origin: FactOrigin::Inferred,
        evidence: vec![EvidenceRef {
            source_id: "src_1".into(),
            start: 0,
            end: 6,
            ..Default::default()
        }],
        source_refs: vec!["evidence_1".into()],
        ..Default::default()
    });
    doc.plot.threads.push(PlotThread {
        id: "thread_1".into(),
        kind: "伏笔".into(),
        title: "门后的证据".into(),
        description: "周沉掌握的证据在最后一刻出现".into(),
        setup_scene: Some(s2.clone()),
        due_scene: Some(s3.clone()),
        related_events: vec!["event_1".into()],
        status: ThreadStatus::Open,
        origin: FactOrigin::Inferred,
        evidence: vec![EvidenceRef {
            source_id: "src_1".into(),
            start: 0,
            end: 6,
            ..Default::default()
        }],
        ..Default::default()
    });

    let beat1 = doc.add_beat(&s1).unwrap();
    let beat2 = doc.add_beat(&s1).unwrap();
    {
        let scene = doc.scene_mut(&s1).unwrap();
        scene.plan.purpose = "让林夏第一次怀疑搭档".into();
        scene.plan.source_refs = vec!["src_1".into()];
        scene.plan.cast = vec![a.clone(), b.clone()];
        scene.plan.location_id = Some("loc_0001".into());
        scene.plan.time = "雨夜".into();
        scene.plan.entry_state.insert(
            a.clone(),
            CharacterState {
                knows: vec!["周沉昨夜不在家".into()],
                ..Default::default()
            },
        );
        scene.plan.exit_state.insert(
            a.clone(),
            CharacterState {
                suspects: vec!["周沉隐瞒身份".into()],
                ..Default::default()
            },
        );
        scene.plan.lookahead = "下一场必须保留铜钥匙".into();
        let beats = &mut scene.plan.beats;
        let first = beats.iter_mut().find(|beat| beat.id == beat1).unwrap();
        first.who = vec![a.clone(), b.clone()];
        first.action = "林夏追问周沉昨夜去了哪里".into();
        first.intent = "确认搭档是否说谎".into();
        first.turn = "回避变成承认一半".into();
        first.change = "林夏开始怀疑".into();
        first.source_refs = vec!["event_1".into()];
        let second = beats.iter_mut().find(|beat| beat.id == beat2).unwrap();
        second.who = vec![b.clone()];
        second.action = "周沉把手停在门把上".into();
        second.turn = "门外传来脚步声".into();
    }
    let narration = doc.add_block(&s1, BlockKind::Narration).unwrap();
    let dialogue = doc.add_block(&s1, BlockKind::Dialogue).unwrap();
    {
        let blocks = &mut doc.scene_mut(&s1).unwrap().draft.as_mut().unwrap().blocks;
        let narration = blocks.iter_mut().find(|b| b.key == narration).unwrap();
        narration.text = "雨下了一整夜。".into();
        narration.source_refs = vec!["evidence_1".into()];
        let dialogue = blocks.iter_mut().find(|b| b.key == dialogue).unwrap();
        dialogue.speaker = Some(a.clone());
        dialogue.text = "你昨晚去了哪里？".into();
        dialogue.beat = Some(beat1.clone());
        dialogue.origin = FactOrigin::Inferred;
    }
    let s2_dialogue = doc.add_block(&s2, BlockKind::Dialogue).unwrap();
    {
        let block = doc
            .scene_mut(&s2)
            .unwrap()
            .draft
            .as_mut()
            .unwrap()
            .blocks
            .iter_mut()
            .find(|b| b.key == s2_dialogue)
            .unwrap();
        block.speaker = Some(b.clone());
        block.text = "有些事我没有说。".into();
    }

    let s3_dialogue = doc.add_block(&s3, BlockKind::Dialogue).unwrap();
    {
        let scene = doc.scene_mut(&s3).unwrap();
        scene.plan.cast = vec![a.clone(), b.clone()];
        let draft = scene.draft.as_mut().unwrap();
        draft.basis = Basis {
            plan_revision: Some(1),
            ledger_revision: Some(0),
            ..Default::default()
        };
        let block = draft
            .blocks
            .iter_mut()
            .find(|b| b.key == s3_dialogue)
            .unwrap();
        block.speaker = Some(a.clone());
        block.text = "门后是什么？".into();
        let accepted = draft.clone();
        scene.accepted = Some(accepted);
        scene.audit.status = AuditStatus::Passed;
        scene.audit.audited_revision = Some(1);
        scene.status = SceneStatus::Accepted;
    }
    doc.ledger.entries.push(LedgerEntry {
        id: "ledger_1".into(),
        scene_id: s3.clone(),
        character_id: a.clone(),
        scene_revision: Some(1),
        changes: vec![StateChange {
            kind: StateChangeKind::Knows,
            value: "门后有录音".into(),
            detail: "林夏看到录音带".into(),
            ..Default::default()
        }],
        origin: FactOrigin::Inferred,
        evidence: vec![EvidenceRef {
            source_id: "src_1".into(),
            start: 0,
            end: 6,
            ..Default::default()
        }],
        ..Default::default()
    });
    doc.ledger.revision = 1;
    doc.header_mut().ledger_revision = 1;
    doc.sync_script_index();
    doc
}

fn temp_script(dir: &tempfile::TempDir, name: &str) -> PathBuf {
    dir.path().join(name)
}

fn save_and_read(document: &Aascript, path: &Path) -> Result<Aascript> {
    let mut session = ScriptSession::new(document.clone());
    session.save_as(path)?;
    Ok(ScriptSession::open(path)?.document().clone())
}

#[test]
fn blank_document_roundtrip() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = temp_script(&dir, "空白 剧本.aascript");
    let doc = Aascript::new("空白", InputKind::Idea);
    let reopened = save_and_read(&doc, &path)?;
    assert_eq!(reopened, doc);
    assert!(doc.scenes.is_empty() && doc.header().episodes.is_empty());
    Ok(())
}

#[test]
fn full_artifacts_roundtrip() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = temp_script(&dir, "完整剧本.aascript");
    let doc = rich_document();
    doc.validate()?;
    let reopened = save_and_read(&doc, &path)?;
    assert_eq!(reopened, doc);
    assert_eq!(reopened.entities.characters.len(), 2);
    assert_eq!(reopened.entities.locations.len(), 1);
    assert_eq!(reopened.entities.organizations.len(), 1);
    assert_eq!(reopened.entities.props.len(), 1);
    assert_eq!(reopened.relations.relations.len(), 1);
    assert_eq!(reopened.plot.events.len(), 1);
    assert_eq!(reopened.plot.threads.len(), 1);
    assert_eq!(reopened.header().episodes[0].scenes.len(), 3);
    assert_eq!(reopened.ledger.entries.len(), 1);
    Ok(())
}

#[test]
fn chinese_and_special_xml_characters_roundtrip() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = temp_script(&dir, "作品 第一稿 中文.aascript");
    let mut doc = Aascript::new("雨夜 <仓库> & \"档案\"", InputKind::Idea);
    doc.header_mut().input.brief = "中文 & <xml> \"引号\" 🐈\r\n第二行".into();
    let episode = doc.add_episode("第一集 & <试播>").unwrap();
    let scene = doc.add_scene(&episode, "标题 <一>").unwrap();
    let key = doc.add_block(&scene, BlockKind::Narration).unwrap();
    let key2 = doc.add_block(&scene, BlockKind::Dialogue).unwrap();
    let character = doc.add_character("林夏 & 周沉");
    {
        let blocks = &mut doc.scene_mut(&scene).unwrap().draft.as_mut().unwrap().blocks;
        blocks[0].text = "控制字符\u{1}与实体 & < > 以及 emoji 🐈".into();
        let second = blocks.iter_mut().find(|b| b.key == key2).unwrap();
        second.speaker = Some(character.clone());
        second.text = "引用 \"引号\" 与 CRLF\r\n下一行。".into();
    }
    let reopened = save_and_read(&doc, &path)?;
    assert_eq!(reopened, doc);
    let block = reopened.scene(&scene).unwrap().draft.as_ref().unwrap().blocks.first().unwrap();
    assert_eq!(block.key, key);
    assert!(block.text.contains("🐈"));
    Ok(())
}

#[test]
fn unknown_extension_fields_survive_roundtrip() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = temp_script(&dir, "扩展字段.aascript");
    let mut doc = rich_document();
    doc.script
        .extra
        .insert("futureRoot".into(), serde_json::json!({"version": "0.9", "list": [1, true]}));
    doc.header_mut()
        .extra
        .insert("futureHeader".into(), serde_json::json!("保留"));
    doc.header_mut()
        .input
        .extra
        .insert("futureInput".into(), serde_json::json!({"target": 3}));
    doc.header_mut().input.target.extra.insert(
        "futureTarget".into(),
        serde_json::json!({"note": "目标设置扩展"}),
    );
    doc.entities.characters[0]
        .extra
        .insert("futureCharacter".into(), serde_json::json!(["a", 2]));
    doc.bible.extra.insert("futureBible".into(), serde_json::json!(null));
    doc.scene_mut("ep01_sc01")
        .unwrap()
        .extra
        .insert("futureScene".into(), serde_json::json!({"status": "preview"}));
    doc.scene_mut("ep01_sc01")
        .unwrap()
        .plan
        .extra
        .insert("futurePlan".into(), serde_json::json!(3.5));
    doc.scene_mut("ep01_sc01")
        .unwrap()
        .draft
        .as_mut()
        .unwrap()
        .extra
        .insert("futureDraft".into(), serde_json::json!({"x": "y"}));
    doc.scene_mut("ep01_sc01")
        .unwrap()
        .draft
        .as_mut()
        .unwrap()
        .blocks[0]
        .extra
        .insert("futureBlock".into(), serde_json::json!({"speaker": "none"}));
    doc.scene_mut("ep01_sc01")
        .unwrap()
        .plan
        .beats[0]
        .extra
        .insert("futureBeat".into(), serde_json::json!(17));
    doc.header_mut().episodes[0].scenes[0]
        .extra
        .insert("futureIndex".into(), serde_json::json!("keep me"));
    doc.script
        .script
        .input
        .constraints[0]
        .extra
        .insert("futureConstraint".into(), serde_json::json!(true));
    let reopened = save_and_read(&doc, &path)?;
    assert_eq!(reopened, doc);
    assert_eq!(reopened.script.extra["futureRoot"]["version"], "0.9");
    assert_eq!(reopened.entities.characters[0].extra["futureCharacter"][1], 2);
    assert_eq!(
        reopened.header().episodes[0].scenes[0].extra["futureIndex"],
        "keep me"
    );
    assert_eq!(reopened.scene("ep01_sc01").unwrap().plan.extra["futurePlan"], 3.5);
    Ok(())
}

#[test]
fn three_input_kinds_roundtrip() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for kind in [InputKind::Idea, InputKind::Description, InputKind::Novel] {
        let path = temp_script(
            &dir,
            &format!(
                "输入-{}.aascript",
                match kind {
                    InputKind::Idea => "idea",
                    InputKind::Description => "description",
                    InputKind::Novel => "novel",
                }
            ),
        );
        let mut doc = Aascript::new("输入类型测试", kind);
        if kind == InputKind::Idea {
            doc.header_mut().input.brief = "一个关于雨夜仓库的原创悬疑故事".into();
        } else if kind == InputKind::Description {
            doc.header_mut().input.brief = "林夏在雨夜来到仓库，发现周沉隐瞒身份。".into();
        } else {
            let novel = dir.path().join("小说 来源.txt");
            fs::write(&novel, "这是一段小说来源文本。")?;
            let fingerprint = fingerprint_file(&novel)?;
            doc.attach_external_source(&novel, &fingerprint)?;
        }
        let reopened = save_and_read(&doc, &path)?;
        assert_eq!(reopened.header().input.kind, kind);
        if kind == InputKind::Novel {
            assert!(!reopened.header().input.source_refs.is_empty());
            let material = &reopened.sources.materials[0];
            assert!(material.content.is_none());
            assert!(material.external_reference.is_some());
            assert_eq!(reopened.references.files[0].size, "这是一段小说来源文本。".len() as u64);
        }
    }
    Ok(())
}

#[test]
fn scene_file_names_match_sha256() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = temp_script(&dir, "场景哈希.aascript");
    let doc = rich_document();
    save_and_read(&doc, &path)?;
    let file = fs::File::open(&path)?;
    let mut archive = ZipArchive::new(file)?;
    let mut scene_count = 0;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let name = entry.name().to_owned();
        if !name.starts_with("scenes/") {
            continue;
        }
        scene_count += 1;
        let mut xml = String::new();
        entry.read_to_string(&mut xml)?;
        let value = aa_typed_xml::decode(&xml)?;
        let id = value["id"].as_str().unwrap();
        let expected = format!("scenes/{:x}.xml", Sha256::digest(id.as_bytes()));
        assert_eq!(name, expected);
    }
    assert_eq!(scene_count, 3);
    Ok(())
}

#[test]
fn reject_duplicate_ids_and_dangling_refs() -> Result<()> {
    let doc = rich_document();
    doc.validate()?;

    let mut duplicate_scene = doc.clone();
    duplicate_scene.scenes[1].id = duplicate_scene.scenes[0].id.clone();
    assert_error(&duplicate_scene, "ID 重复");

    let mut duplicate_entity = doc.clone();
    duplicate_entity.entities.locations[0].id = duplicate_entity.entities.characters[0].id.clone();
    assert_error(&duplicate_entity, "ID 重复");

    let mut dangling_relation = doc.clone();
    dangling_relation.relations.relations[0].from = "missing".into();
    assert_error(&dangling_relation, "起点不存在");

    let mut dangling_cast = doc.clone();
    dangling_cast.scenes[0].plan.cast.push("missing".into());
    assert_error(&dangling_cast, "出场人物不存在");

    let mut dangling_speaker = doc.clone();
    dangling_speaker.scenes[1]
        .draft
        .as_mut()
        .unwrap()
        .blocks[0]
        .speaker = Some("missing".into());
    assert_error(&dangling_speaker, "不存在的人物");

    let mut dangling_episode = doc.clone();
    dangling_episode.scenes[0].episode_id = "ep99".into();
    assert_error(&dangling_episode, "不存在的分集");

    let mut dangling_scene = doc.clone();
    dangling_scene.relations.relations[0].valid_until = Some("ep99_sc99".into());
    assert_error(&dangling_scene, "结束场次不存在");

    let mut dangling_event_scene = doc.clone();
    dangling_event_scene.plot.events[0].scene_id = Some("ep99_sc99".into());
    assert_error(&dangling_event_scene, "不存在的场次");

    let mut dangling_source = doc.clone();
    dangling_source.scenes[0]
        .draft
        .as_mut()
        .unwrap()
        .blocks[0]
        .source_refs = vec!["missing".into()];
    assert_error(&dangling_source, "不存在的来源");

    let mut dangling_event = doc.clone();
    dangling_event.plot.threads[0].related_events = vec!["missing".into()];
    assert_error(&dangling_event, "不存在的事件");
    Ok(())
}

fn assert_error(document: &Aascript, needle: &str) {
    let error = document.validate().expect_err("expected validation failure");
    let message = format!("{error:#}");
    assert!(
        message.contains(needle),
        "expected {needle:?} in {message:?}"
    );
}

fn rewrite_zip(
    source: &Path,
    target: &Path,
    mut transform: impl FnMut(&str, Vec<u8>) -> Result<Vec<(String, Vec<u8>)>>,
) -> Result<()> {
    let mut archive = ZipArchive::new(fs::File::open(source)?)?;
    let mut writer = ZipWriter::new(fs::File::create(target)?);
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let name = entry.name().to_owned();
        let mut data = Vec::new();
        entry.read_to_end(&mut data)?;
        for (new_name, new_data) in transform(&name, data)? {
            writer.start_file(
                new_name,
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
            )?;
            writer.write_all(&new_data)?;
        }
    }
    writer.finish()?;
    Ok(())
}

fn rewrite_script_xml(source: &Path, target: &Path, mut transform: impl FnMut(&mut serde_json::Value)) -> Result<()> {
    rewrite_zip(source, target, |name, data| {
        if name != "script.xml" {
            return Ok(vec![(name.to_owned(), data)]);
        }
        let text = String::from_utf8(data)?;
        let mut value = aa_typed_xml::decode(&text)?;
        transform(&mut value);
        Ok(vec![("script.xml".into(), aa_typed_xml::encode(&value).into_bytes())])
    })
}

#[test]
fn reject_wrong_format_and_future_version() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let good = temp_script(&dir, "正常.aascript");
    save_and_read(&rich_document(), &good)?;

    let wrong_format = temp_script(&dir, "错误格式.aascript");
    rewrite_script_xml(&good, &wrong_format, |value| {
        value["format"] = serde_json::json!("AnimationAgent");
    })?;
    let error = ScriptSession::open(&wrong_format).err().expect("wrong format");
    assert!(format!("{error:#}").contains("不是 AnimationAgentScript"), "{error:#}");

    let future = temp_script(&dir, "未来版本.aascript");
    rewrite_script_xml(&good, &future, |value| {
        value["version"] = serde_json::json!(2);
    })?;
    let error = ScriptSession::open(&future).err().expect("future version");
    assert!(format!("{error:#}").contains("不支持的剧本格式版本"), "{error:#}");

    let project_extension = temp_script(&dir, "错误工程.aaproj");
    fs::copy(&good, &project_extension)?;
    let error = ScriptSession::open(&project_extension).err().expect("aaproj");
    assert!(format!("{error:#}").contains(".aaproj"), "{error:#}");
    Ok(())
}

#[test]
fn reject_corrupt_and_unsafe_archives() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = temp_script(&dir, "损坏.aascript");
    fs::write(&path, b"definitely not a zip")?;
    let error = ScriptSession::open(&path).err().expect("corrupt zip");
    assert!(format!("{error:#}").contains("损坏的 .aascript"), "{error:#}");

    // A valid ZIP may legally contain duplicate central-directory names. The
    // reader must not silently choose one.
    let duplicate = temp_script(&dir, "重复条目.aascript");
    fs::write(
        &duplicate,
        stored_zip(&[
            ("script.xml", b"<object/>"),
            ("script.xml", b"<object/>"),
        ]),
    )?;
    let error = ScriptSession::open(&duplicate).err().expect("duplicate entry");
    assert!(format!("{error:#}").contains("重复条目"), "{error:#}");

    let unsafe_path = temp_script(&dir, "越界条目.aascript");
    fs::write(
        &unsafe_path,
        stored_zip(&[("../evil.xml", b"<object/>")]),
    )?;
    let error = ScriptSession::open(&unsafe_path).err().expect("unsafe path");
    assert!(format!("{error:#}").contains("不安全的剧本条目路径"), "{error:#}");
    assert!(!dir.path().join("evil.xml").exists());

    let good = temp_script(&dir, "预算.aascript");
    save_and_read(&rich_document(), &good)?;
    let error = screenplay_core::package::read_with_limits(
        &good,
        ReadLimits {
            max_entry: 32,
            max_total: 1024,
            max_entries: 100,
        },
    )
    .err()
    .expect("xml budget");
    assert!(format!("{error:#}").contains("超出大小预算"), "{error:#}");

    let corrupt_xml = temp_script(&dir, "损坏XML.aascript");
    rewrite_zip(&good, &corrupt_xml, |name, data| {
        if name == "script.xml" {
            Ok(vec![("script.xml".into(), b"<not-xml".to_vec())])
        } else {
            Ok(vec![(name.to_owned(), data)])
        }
    })?;
    let error = ScriptSession::open(&corrupt_xml).err().expect("corrupt xml");
    assert!(format!("{error:#}").contains("XML"), "{error:#}");
    Ok(())
}

#[test]
fn reject_scene_index_and_file_mismatch() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let good = temp_script(&dir, "正常场景.aascript");
    let doc = rich_document();
    save_and_read(&doc, &good)?;

    let renamed = temp_script(&dir, "错误哈希.aascript");
    let first_scene = format!("scenes/{:x}.xml", Sha256::digest(b"ep01_sc01"));
    rewrite_zip(&good, &renamed, |name, data| {
        if name == first_scene {
            Ok(vec![("scenes/0000000000000000000000000000000000000000000000000000000000000000.xml".into(), data)])
        } else {
            Ok(vec![(name.to_owned(), data)])
        }
    })?;
    let error = ScriptSession::open(&renamed).err().expect("hash mismatch");
    assert!(format!("{error:#}").contains("场景索引与实际文件不一致"), "{error:#}");

    let missing = temp_script(&dir, "缺失场景.aascript");
    rewrite_zip(&good, &missing, |name, data| {
        if name.starts_with("scenes/") {
            Ok(vec![])
        } else {
            Ok(vec![(name.to_owned(), data)])
        }
    })?;
    let error = ScriptSession::open(&missing).err().expect("missing scene");
    assert!(format!("{error:#}").contains("缺少 scenes/"), "{error:#}");

    let wrong_id = temp_script(&dir, "场景ID错误.aascript");
    rewrite_zip(&good, &wrong_id, |name, data| {
        if name.starts_with("scenes/") {
            let text = String::from_utf8(data.clone())?;
            let mut value = aa_typed_xml::decode(&text)?;
            value["id"] = serde_json::json!("ep01_sc99");
            return Ok(vec![(name.to_owned(), aa_typed_xml::encode(&value).into_bytes())]);
        }
        Ok(vec![(name.to_owned(), data)])
    })?;
    let error = ScriptSession::open(&wrong_id).err().expect("scene id mismatch");
    assert!(format!("{error:#}").contains("场景文件与索引 ID 不一致"), "{error:#}");
    Ok(())
}

#[test]
fn reject_unaccepted_scene_in_ledger() -> Result<()> {
    let mut doc = rich_document();
    let planned = doc
        .scenes
        .iter()
        .find(|scene| scene.id != doc.ledger.entries[0].scene_id)
        .unwrap()
        .id
        .clone();
    doc.ledger.entries[0].scene_id = planned;
    assert_error(&doc, "未采纳场次进入连续性账本");
    Ok(())
}

#[test]
fn failed_save_keeps_original_file() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = temp_script(&dir, "原文件.aascript");
    let mut session = ScriptSession::new(rich_document());
    session.save_as(&path)?;
    let before = fs::read(&path)?;
    let duplicate = session.document().scenes[0].id.clone();
    session.document_mut().scenes[1].id = duplicate;
    let error = session.save().expect_err("invalid document must not save");
    assert!(format!("{error:#}").contains("ID 重复"), "{error:#}");
    assert_eq!(fs::read(&path)?, before);
    Ok(())
}

#[test]
fn second_writer_is_read_only() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = temp_script(&dir, "单写入者.aascript");
    let mut first = ScriptSession::new(rich_document());
    first.save_as(&path)?;
    let second = ScriptSession::open(&path)?;
    assert!(!first.is_read_only());
    assert!(second.is_read_only());
    assert!(second.read_only_reason().unwrap().contains("只读"));
    let mut second = second;
    assert!(second.save().is_err());
    drop(first);
    let third = ScriptSession::open(&path)?;
    assert!(!third.is_read_only());
    Ok(())
}

#[test]
fn deleting_character_handles_draft_speaker_references() -> Result<()> {
    let mut doc = Aascript::new("人物删除", InputKind::Idea);
    let character = doc.add_character("林夏");
    let episode = doc.add_episode("第一集")?;
    let scene = doc.add_scene(&episode, "开场")?;
    let key = doc.add_block(&scene, BlockKind::Dialogue)?;
    doc.scene_mut(&scene)
        .unwrap()
        .draft
        .as_mut()
        .unwrap()
        .blocks
        .iter_mut()
        .find(|b| b.key == key)
        .unwrap()
        .speaker = Some(character.clone());
    doc.validate()?;
    let cleared = doc.remove_character(&character)?;
    assert_eq!(cleared, 1);
    assert!(
        doc.scene(&scene)
            .unwrap()
            .draft
            .as_ref()
            .unwrap()
            .blocks[0]
            .speaker
            .is_none()
    );
    doc.validate()?;

    let mut accepted = doc.clone();
    let second = accepted.add_character("周沉");
    let accepted_scene = &mut accepted.scenes[0];
    accepted_scene
        .draft
        .as_mut()
        .unwrap()
        .blocks[0]
        .speaker = Some(second.clone());
    accepted_scene.accepted = accepted_scene.draft.clone();
    accepted_scene.status = SceneStatus::Accepted;
    accepted.sync_script_index();
    accepted.validate()?;
    assert!(accepted.remove_character(&second).is_err());
    Ok(())
}

#[test]
fn scene_reorder_keeps_ids_and_content() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = temp_script(&dir, "场次排序.aascript");
    let mut doc = rich_document();
    let before = doc
        .scenes
        .iter()
        .map(|scene| {
            (
                scene.id.clone(),
                (
                    scene.title.clone(),
                    scene.plan.clone(),
                    scene.draft.clone(),
                    scene.accepted.clone(),
                ),
            )
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    let last = doc
        .scenes
        .iter()
        .max_by_key(|scene| scene.order)
        .unwrap()
        .id
        .clone();
    assert!(doc.move_scene(&last, -1)?);
    doc.validate()?;
    for (id, content) in &before {
        let scene = doc.scene(id).unwrap();
        assert_eq!(
            (
                scene.title.clone(),
                scene.plan.clone(),
                scene.draft.clone(),
                scene.accepted.clone()
            ),
            *content
        );
    }
    assert_eq!(doc.scene(&last).unwrap().order, 2);
    let reopened = save_and_read(&doc, &path)?;
    assert_eq!(reopened, doc);
    Ok(())
}

#[test]
fn offline_session_needs_no_agent_runtime() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = temp_script(&dir, "离线.aascript");
    let doc = rich_document();
    let mut session = ScriptSession::new(doc.clone());
    session.save_as(&path)?;
    let reopened = ScriptSession::open(&path)?;
    assert_eq!(reopened.document(), &doc);
    assert!(reopened.path().is_some());
    Ok(())
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// Minimal stored ZIP builder. The standard writer rejects duplicate names, but
/// real-world malformed archives can contain them and the reader must reject
/// them deterministically.
fn stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut directory = Vec::new();
    for (name, data) in entries {
        let offset = out.len() as u32;
        let name = name.as_bytes();
        let crc = crc32(data);
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name);
        out.extend_from_slice(data);

        directory.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        directory.extend_from_slice(&20u16.to_le_bytes());
        directory.extend_from_slice(&20u16.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&crc.to_le_bytes());
        directory.extend_from_slice(&(data.len() as u32).to_le_bytes());
        directory.extend_from_slice(&(data.len() as u32).to_le_bytes());
        directory.extend_from_slice(&(name.len() as u16).to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0u32.to_le_bytes());
        directory.extend_from_slice(&offset.to_le_bytes());
        directory.extend_from_slice(name);
    }
    let directory_offset = out.len() as u32;
    out.extend_from_slice(&directory);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(directory.len() as u32).to_le_bytes());
    out.extend_from_slice(&directory_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[test]
fn minimal_zip_builder_is_well_formed() -> Result<()> {
    let bytes = stored_zip(&[("a.txt", b"hello")]);
    let mut archive = ZipArchive::new(std::io::Cursor::new(bytes))?;
    let mut text = String::new();
    archive.by_name("a.txt")?.read_to_string(&mut text)?;
    assert_eq!(text, "hello");
    Ok(())
}

#[test]
fn write_acceptance_fixture_for_gui_smoke() -> Result<()> {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/screenplay-smoke");
    fs::create_dir_all(&directory)?;
    let path = directory.join("验收剧本.aascript");
    let doc = rich_document();
    let reopened = save_and_read(&doc, &path)?;
    assert_eq!(reopened, doc);
    Ok(())
}

#[test]
fn external_source_fingerprint_is_recorded_without_embedding() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let novel = dir.path().join("长篇小说 来源.txt");
    fs::write(&novel, "第一章 雨夜\n林夏来到仓库。\n")?;
    let fingerprint = fingerprint_file(&novel)?;
    let mut doc = Aascript::new("改编", InputKind::Novel);
    let source = doc.attach_external_source(&novel, &fingerprint)?;
    assert_eq!(doc.header().input.source_refs, vec![source.clone()]);
    assert!(doc.sources.materials[0].content.is_none());
    assert_eq!(doc.references.files.len(), 1);
    assert_eq!(doc.references.files[0].sha256, fingerprint.sha256);
    assert_eq!(doc.references.files[0].size, fingerprint.size);
    let path = temp_script(&dir, "改编.aascript");
    let reopened = save_and_read(&doc, &path)?;
    assert!(reopened.sources.materials[0].content.is_none());
    assert_eq!(reopened.sources.materials[0].external_reference.as_deref(), Some("ref_0001"));
    assert_eq!(reopened.header().input.kind, InputKind::Novel);
    Ok(())
}
