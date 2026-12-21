use super::screenplay_import::{apply, block, first_plan, project, save_source, source_document};
use crate::project::document::Document;
use crate::project::screenplay;
use anyhow::Context;
use screenplay_core::BlockKind;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

#[test]
#[ignore]
fn generate_sp04_fixtures() -> anyhow::Result<()> {
    let dir = PathBuf::from(
        std::env::var_os("SP04_FIXTURE_DIR").context("需要 SP04_FIXTURE_DIR 输出目录")?,
    );
    fs::create_dir_all(&dir)?;
    for name in [
        "测试 工程.aaproj",
        "动画工程-空.aaproj",
        "动画工程-已导入.aaproj",
        "动画工程-冲突.aaproj",
        "剧本设计-v1.aascript",
        "剧本设计-v2.aascript",
        "old-line.mp3",
    ] {
        let _ = fs::remove_file(dir.join(name));
    }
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
    let v1 = dir.join("剧本设计-v1.aascript");
    save_source(&v1, &source);

    let (mut base_doc, temp_project) = project(&dir);
    base_doc.p["meta"]["name"] = json!("SP04 示例工程");
    base_doc.save()?;
    let base = dir.join("动画工程-空.aaproj");
    fs::copy(&temp_project, &base)?;
    let _ = fs::remove_file(&temp_project);

    let imported = dir.join("动画工程-已导入.aaproj");
    fs::copy(&base, &imported)?;
    let mut imported_doc = Document::open(&imported)?;
    let loaded = screenplay::load_source(&v1)?;
    let (_, plan) = first_plan(&imported_doc, &loaded, true);
    apply(&mut imported_doc, &plan);

    {
        let scene = source.scene_mut(&scene_id).unwrap();
        scene.title = "雨夜来客 · 修订".into();
        let accepted = scene.accepted.as_mut().unwrap();
        accepted.revision = 2;
        accepted
            .blocks
            .iter_mut()
            .find(|block| block.key == "d1")
            .unwrap()
            .text = "第二版：你昨晚究竟去了哪里？".into();
        accepted
            .blocks
            .iter_mut()
            .find(|block| block.key == "d3")
            .unwrap()
            .text = "第二版：副本在这里。".into();
    }
    source.sync_script_index();
    source.validate()?;
    let v2 = dir.join("剧本设计-v2.aascript");
    save_source(&v2, &source);

    let conflict = dir.join("动画工程-冲突.aaproj");
    fs::copy(&imported, &conflict)?;
    let mut conflict_doc = Document::open(&conflict)?;
    {
        let scene = &mut conflict_doc.p["episodes"][0]["scenes"][0];
        let blocks = scene["script"].as_array_mut().unwrap();
        blocks[0]["text"] = json!("工程人工修改的台词（待核对）");
        blocks[2]["ttsConfig"] = json!({
            "audioPath": "old-line.mp3",
            "duration": 700,
            "aaLipKeys": [[0, "rest"], [120, "open"]],
            "aaPerformance": {"id": "old-perf", "audioPath": "old-line.mp3", "keys": [[0, 0]]},
            "futureTtsField": "keep"
        });
        blocks[2]["aaSubtitleCues"] =
            json!([{"text": "旧的手工字幕", "startMs": 0, "endMs": 600}]);
    }
    fs::write(dir.join("old-line.mp3"), b"old synthesized media")?;
    conflict_doc.save()?;
    println!("SP04 fixtures written to {}", dir.display());
    Ok(())
}
