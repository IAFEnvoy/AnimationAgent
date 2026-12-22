use super::*;
use aa_agent_api::{AgentEvent, DeltaChannel, SingleStageRequest};
use anyhow::{Result, ensure};
use index_store::{IndexStore, LocalBuildRequest};
use screenplay_core::{
    serial::{self, Mode, Options},
    source_index::summary::{INDEX_VERSION, MATERIAL_PROMPT_VERSION},
    workflow::{material::*, *},
};

fn generate(req: &SingleStageRequest) -> Result<String> {
    let mut text = String::new();
    let mut finished = false;
    aa_agent_api::client::start(req, None, |ev| match ev {
        AgentEvent::Delta {
            channel: DeltaChannel::Answer,
            text: part,
            ..
        } => text.push_str(&part),
        AgentEvent::Finished { .. } => finished = true,
        AgentEvent::Failed { message, .. } => panic!("{message}"),
        _ => {}
    })?;
    ensure!(finished, "DLL did not finish");
    Ok(text)
}

#[test]
#[ignore = "Windows: requires existing target/release/aa_agent.dll"]
fn two_episodes() -> Result<()> {
    if std::env::var_os("QA09_CHILD").is_none() {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let exe = root.join("qa09.exe");
        std::fs::copy(std::env::current_exe()?, &exe)?;
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/release/aa_agent.dll"),
            root.join("aa_agent.dll"),
        )?;
        let status = Command::new(exe)
            .env("QA09_CHILD", "1")
            .env("SP05_DELIVERY_DIR", root)
            .env("LOCALAPPDATA", root.join("isolated-config"))
            .args(["--ignored", "--exact", "qa09::two_episodes", "--nocapture"])
            .status()?;
        ensure!(status.success(), "QA09 subprocess failed");
        return Ok(());
    }
    let server = MockServer::start(0);
    let dir = delivery_dir();
    let config = dir.join("isolated-config");
    assert_eq!(
        std::env::var_os("LOCALAPPDATA").unwrap(),
        config.as_os_str()
    );
    write_mock_config(&config, &server.base());
    let store = IndexStore::open(dir.join("cache.db"))?;
    let path = dir.join("总稿.aascript");
    let txt = dir.join("原创.txt");
    let raw = format!(
        "第一章 雨夜\n{}第二段独有暗号{}\n第二章 远方\n后文绝密",
        (0..6)
            .map(|n| format!("{n}林夏在旧仓库检查玉佩，周沉记录线索。"))
            .collect::<String>(),
        (6..13)
            .map(|n| format!("{n}周沉记录线索，林夏在旧仓库检查玉佩。"))
            .collect::<String>()
    );
    std::fs::write(&txt, &raw)?;
    let mut d = Aascript::new("总稿", InputKind::Novel);
    let id = d.attach_external_source(&txt, &fingerprint_file(&txt)?)?;
    let build = |doc: &Aascript| -> Result<_> {
        Ok(store
            .build_scoped(
                &LocalBuildRequest {
                    document_id: &doc.header().id,
                    source_id: &id,
                    source_title: "原创",
                    raw: raw.as_bytes(),
                    old: None,
                    model: "mock-model",
                    prompt_version: MATERIAL_PROMPT_VERSION,
                    spec_version: INDEX_VERSION,
                    chunk_chars: 1200,
                },
                serial::binding(doc)?.as_ref(),
                &|| false,
                &mut |_, _| {},
            )?
            .portable)
    };
    d.sources.index = build(&d)?;
    let rt = store.load_runtime(&d.header().id, &d.sources.index)?;
    let book = serial::plan(
        &d,
        &rt,
        Options {
            mode: Mode::Timed,
            minutes: 1,
            rate: 100,
            continuity: true,
            ..Default::default()
        },
    )?;
    assert_eq!(book.slots[1].first, 1);
    d.header_mut()
        .extra
        .insert(serial::BOOK.into(), serde_json::to_value(&book)?);
    package::write(&path, &d, false)?;
    let mut episodes = Vec::new();
    // The workbench rewrites an episode by creating a fresh child from its slot.
    for (run, i) in [0, 1, 0].into_iter().enumerate() {
        let start = server.requests().len();
        let mut ep = book.child(&d, &path, i, if i == 1 { episodes.first() } else { None })?;
        let binding = serial::binding(&ep)?.unwrap();
        if i == 1 {
            assert_eq!(binding.previous, serial::digest(&episodes[0])?);
            assert!(!binding.recap.is_empty());
        }
        ep.sources.index = build(&ep)?;
        let ctx = store.load_runtime(&ep.header().id, &ep.sources.index)?;
        let scoped = ctx
            .all_chunks()
            .map(|chunk| chunk.text.to_string())
            .collect::<Vec<_>>();
        for chunk in ctx.all_chunks() {
            let request = material_request(&ep, chunk, &format!("qa09-card-{run}"), "mock-model")?;
            let card = parse_material_card(
                &generate(&request)?,
                chunk,
                "mock-model",
                MATERIAL_PROMPT_VERSION,
                &ep.sources.index.generation,
            )?;
            ep.sources.index.cards.push(card);
        }
        let sources = WorkflowSources::indexed(&ep, Arc::new(ctx))?;
        ep = start_workflow(&ep, &format!("qa09-run-{run}"), &sources)?;
        for _ in 0..16 {
            match ep.header().workflow.phase {
                WorkflowPhase::AwaitingOutlineApproval => ep = confirm_outline(&ep, false)?,
                WorkflowPhase::AwaitingPlanApproval => ep = confirm_plan(&ep, false)?,
                WorkflowPhase::AwaitingSceneAcceptance => {
                    if i == 0 {
                        assert!(book.child(&d, &path, 1, Some(&ep)).is_err());
                    }
                    ep = accept_scene(&ep, false)?;
                }
                WorkflowPhase::Completed => break,
                _ => {
                    let (next, call) = schedule_next(&ep, &sources)?;
                    ep = next;
                    if let Some(call) = call {
                        let text = generate(&call.request)?;
                        let output = parse_and_validate_for_call(
                            &call,
                            &text,
                            &ep,
                            &sources,
                            call.request.output.max_chars,
                        )?;
                        ep = apply_model_output(&ep, &call, &output, &[None], &sources)?;
                    }
                }
            }
        }
        assert_eq!(ep.header().workflow.phase, WorkflowPhase::Completed);
        let requests = server.requests();
        let sent = &requests[start..];
        assert!(sent.len() >= 7);
        for r in sent {
            let (_, input) = workflow_input(&r.body).unwrap();
            if r.answer_kind == "material" {
                assert!(scoped.iter().any(|text| input["text"] == *text));
            } else {
                assert_eq!(input["serialEpisode"]["number"], i + 1);
                assert_eq!(input["serialEpisode"]["previousEpisodeData"], binding.recap);
                if let Some(chunks) = input["allowedChunks"].as_array() {
                    for chunk in chunks {
                        assert!(scoped.iter().any(|text| chunk["text"] == *text));
                    }
                }
            }
            assert!(!r.raw.contains("后文绝密") && !r.raw.contains("总稿.aascript"));
            if i == 0 {
                assert!(!r.raw.contains("第二段独有暗号"));
            }
        }
        if i == 1 {
            assert!(sent.iter().any(|r| r.raw.contains("第二段独有暗号")));
        }
        let file = dir.join(format!("ep{run}.aascript"));
        package::write(&file, &ep, false)?;
        let saved = package::read(&file)?;
        book.check(&d, &saved, i)?;
        assert!(serial::accepted(&saved));
        episodes.push(saved);
    }
    let old = serial::binding(&episodes[1])?.unwrap();
    assert_ne!(serial::digest(&episodes[2])?, old.previous);
    let replacement = book.child(&d, &path, 1, Some(&episodes[2]))?;
    assert_eq!(
        serial::binding(&replacement)?.unwrap().previous,
        serial::digest(&episodes[2])?
    );
    if let Some(out) = std::env::var_os("QA09_EXPORT") {
        for i in 0..2 {
            let file = format!("ep{i}.aascript");
            let mut target = std::fs::File::create_new(Path::new(&out).join(&file))?;
            std::io::copy(&mut std::fs::File::open(dir.join(file))?, &mut target)?;
        }
    }
    Ok(())
}
