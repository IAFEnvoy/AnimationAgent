use super::*;
use screenplay_core::{
    serial::{self, Mode, Options},
    source_index::*,
    *,
};
#[test]
fn sp07_schedule_reopen_and_isolate_split_chapters() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = IndexStore::open(dir.path().join("cache.db"))?;
    let raw = format!(
        "第一章 雨夜\r\n{}\r\n第二章 晨光\r\n破晓。\r\n第三章 午后\r\n后文秘密。",
        "林夏🌙沿着河岸寻找木匣。".repeat(40)
    );
    let txt = dir.path().join("原创.txt");
    std::fs::write(&txt, &raw)?;
    let mut d = Aascript::new("总稿", InputKind::Novel);
    let id = d.attach_external_source(&txt, &fingerprint_file(&txt)?)?;
    let build = |doc: &Aascript, text: &str| {
        let binding = serial::binding(doc)?;
        store.build_scoped(
            &LocalBuildRequest {
                document_id: &doc.header().id,
                source_id: &id,
                source_title: "原创",
                raw: text.as_bytes(),
                old: None,
                model: "mock",
                prompt_version: MATERIAL_PROMPT_VERSION,
                spec_version: INDEX_VERSION,
                chunk_chars: 1200,
            },
            binding.as_ref(),
            &|| false,
            &mut |_, _| {},
        )
    };
    d.sources.index = build(&d, &raw)?.portable;
    let rt = store.load_runtime(&d.header().id, &d.sources.index)?;
    let schedule = |mode, custom: &str| {
        serial::plan(
            &d,
            &rt,
            Options {
                mode,
                custom: custom.into(),
                minutes: 1,
                rate: 100,
                continuity: false,
                ..Default::default()
            },
        )
    };
    assert_eq!(schedule(Mode::Chapter, "")?.slots.len(), 3);
    assert_eq!(schedule(Mode::Group, "")?.slots.len(), 2);
    assert_eq!(schedule(Mode::Custom, "1,2-3")?.slots.len(), 2);
    for bad in ["1,3", "1-2,2-3", "1-2", "0-3", "3-1"] {
        assert!(schedule(Mode::Custom, bad).is_err());
    }
    let mut book = schedule(Mode::Timed, "")?;
    assert!(book.slots.len() > 3);
    assert_eq!(book.slots.last().unwrap().last, 3);
    let path = dir.path().join("总稿.aascript");
    d.header_mut()
        .extra
        .insert(serial::BOOK.into(), serde_json::to_value(&book)?);
    package::write(&path, &d, false)?;
    let d = package::read(&path)?;
    assert_eq!(serial::book(&d)?.unwrap(), book);
    let mut body = String::new();
    for (i, s) in book.slots.iter().enumerate() {
        let mut ep = book.child(&d, &path, i, None)?;
        let file = dir.path().join(format!("{i}.aascript"));
        assert!(workflow::load_sources(&ep, Some(&file)).is_err());
        assert!(build(&ep, &raw.replace("秘密", "机密")).is_err());
        ep.sources.index = build(&ep, &raw)?.portable;
        package::write(&file, &ep, false)?;
        assert!(package::write(&file, &ep, false).is_err());
        let ep = package::read(&file)?;
        book.check(&d, &ep, i)?;
        let scoped = store.load_runtime(&ep.header().id, &ep.sources.index)?;
        let text = scoped
            .all_chunks()
            .map(|c| c.text.as_ref())
            .collect::<String>();
        assert_eq!(text.chars().count(), s.chars);
        assert!(s.chars <= 100);
        body += &text;
        if i == 0 {
            assert!(!text.contains("秘密"));
            assert!(store.search_active(&ep.header().id, "秘密", 5)?.is_empty());
        }
        let sources = workflow::WorkflowSources::indexed(&ep, std::sync::Arc::new(scoped))?;
        let started = workflow::start_workflow(&ep, "sp07-run", &sources)?;
        let prompt = workflow::prompt::build_prompt(
            &workflow::WorkflowAction::GenerateAnalysis,
            &started,
            &sources,
            None,
        )?;
        assert_eq!(prompt.input["serialEpisode"]["number"], i + 1);
        if i == 0 {
            let json = prompt.input.to_string();
            assert!(!json.contains("后文秘密") && !json.contains("总稿.aascript"));
        }
    }
    assert_eq!(
        body,
        rt.all_chunks().map(|c| c.text.as_ref()).collect::<String>()
    );
    book.options.continuity = true;
    assert!(book.child(&d, &path, 1, None).is_err());
    let mut prev = book.child(&d, &path, 0, None)?;
    let episode = prev.add_episode("雨夜")?;
    let scene = prev.add_scene(&episode, "木匣失踪")?;
    assert!(book.child(&d, &path, 1, Some(&prev)).is_err());
    let sc = prev.scene_mut(&scene).unwrap();
    sc.status = SceneStatus::Accepted;
    sc.accepted = Some(Default::default());
    let new = book.child(&d, &path, 1, Some(&prev))?;
    assert!(serial::binding(&new)?.unwrap().recap.contains("木匣失踪"));
    assert!(new.scenes.is_empty());
    prev.scene_mut(&scene).unwrap().stale = true;
    assert!(book.child(&d, &path, 1, Some(&prev)).is_err());
    assert!(serial::sibling(&path, "../x.aascript").is_err());
    Ok(())
}
