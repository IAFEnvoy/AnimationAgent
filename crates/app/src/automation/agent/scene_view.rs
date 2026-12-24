//! A read projection, never a source for whole-setup writes.
use super::*;
pub(super) const HINT: &str = "当前快照即 read_scene 的结果，无需重复读取。若 projected=true，setup 已省略矢量和密集关键帧，不得 set_setup；可用 read_scene_detail 按对象 ID 和相对 JSON Pointer 分页取细节。preview_commands 成功后优先单独用 apply_cached_commands 传返回的 preview_id 提交，无需重写命令。写工具成功即结束，提交前检查预览里的 quality。";
pub(super) struct View {
    pub snapshot: V,
}
fn reduce(value: &mut V) -> bool {
    let mut changed = false;
    match value {
        V::Object(map) => {
            for (key, v) in map {
                if matches!(
                    key.as_str(),
                    "aaVector" | "aaSymbolFrames" | "imageData" | "audioData" | "base64"
                ) || (key == "keyframes" && v.as_array().is_some_and(|a| a.len() > 8))
                {
                    *v = json!({"omitted":true,"count":v.as_array().map(Vec::len)});
                    changed = true;
                } else {
                    changed |= reduce(v)
                }
            }
        }
        V::Array(a) => {
            for v in a {
                changed |= reduce(v)
            }
        }
        _ => {}
    }
    changed
}
impl View {
    pub fn new(scene: &V) -> Self {
        let mut snapshot = mcp::snapshot(scene);
        if reduce(&mut snapshot["scene"]["setup"]) {
            snapshot["projected"] = json!(true);
        }
        Self { snapshot }
    }
    pub fn configure(&self, tools: &mut Vec<V>) {
        let string = json!({"type":"string"});
        for (name, description, properties, required) in [
            (
                "apply_cached_commands",
                "Submit the latest successful preview_commands of this task by preview_id, once, alone.",
                json!({"preview_id":string}),
                json!(["preview_id"]),
            ),
            (
                "read_scene_detail",
                "Read original object JSON by id and relative JSON pointer, e.g. /animations/walk/tracks/0/keyframes. offset counts characters.",
                json!({"object":string,"path":string,"offset":{"type":"integer","minimum":0}}),
                json!(["object", "path"]),
            ),
        ] {
            tools.push(json!({"type":"function","function":{"name":name,"description":description,"parameters":{"type":"object","properties":properties,"required":required,"additionalProperties":false}}}));
        }
    }
    pub fn call(&self, s: &V, name: &str, args: &V, cache: &mut Option<V>) -> Result<mcp::Outcome> {
        match name {
            "read_scene" if args["scene"] == s["id"] => {
                return Ok(mcp::Outcome::Read(self.snapshot.clone()));
            }
            "read_scene_detail" => {
                let object = args["object"].as_str().context("缺少对象 ID")?;
                let o = s["setup"]["objects"]
                    .as_array()
                    .and_then(|a| a.iter().find(|o| o["id"] == object))
                    .context("对象不存在")?;
                let field = o
                    .pointer(args["path"].as_str().context("需要相对 JSON Pointer")?)
                    .context("字段不存在")?;
                let text = field.to_string();
                let offset = args["offset"].as_u64().unwrap_or_default() as usize;
                ensure!(offset <= text.len(), "偏移越界");
                let mut iter = text.chars().skip(offset);
                let page: String = iter.by_ref().take(4096).collect();
                return Ok(mcp::Outcome::Read(
                    json!({"json_fragment":page,"next_offset":iter.next().map(|_|offset+4096)}),
                ));
            }
            "preview_commands" => *cache = None,
            "apply_cached_commands" => {
                let saved = cache.as_ref().context("请先重新预览命令")?;
                ensure!(
                    args["preview_id"] == version(saved)
                        && args.as_object().is_some_and(|m| m.len() == 1),
                    "预览 ID 已失效或参数多余，请重新预览"
                );
                return self.call(s, "apply_commands", saved, &mut None);
            }
            _ => {}
        }
        if self.snapshot["projected"] == true
            && matches!(name, "preview_commands" | "apply_commands")
        {
            ensure!(
                !args["commands"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|c| c["op"] == "set_setup")),
                "精简场景禁止整体替换 setup，请使用局部命令或轨道编辑"
            );
        }
        let mut result = mcp::scoped(s, name, args)?;
        if name == "preview_commands"
            && let mcp::Outcome::Read(v) = &mut result
        {
            v["preview_id"] = json!(version(args));
            *cache = Some(args.clone());
        }
        Ok(result)
    }
}

#[test]
fn projection_and_cached_write_preserve_original_geometry() -> Result<()> {
    let mut s = blank("s", "demo");
    s["setup"]["objects"] = json!([{"id":"o","type":"prop","aaVector":"x".repeat(80000),"parentId":"p","rotation":0.5}]);
    let view = View::new(&s);
    assert!(view.snapshot.to_string().len() < 4000);
    assert_eq!(
        view.snapshot["scene"]["setup"]["objects"][0]["rotation"],
        0.5
    );
    let mut cache = None;
    let args = json!({"scene":"s","revision":version(&s),"commands":[{"op":"title","text":"new"}]});
    let mcp::Outcome::Read(v) = view.call(&s, "preview_commands", &args, &mut cache)? else {
        panic!()
    };
    assert!(
        view.call(
            &s,
            "apply_cached_commands",
            &json!({"preview_id":"stale"}),
            &mut cache
        )
        .is_err()
    );
    let mcp::Outcome::Write(new) = view.call(
        &s,
        "apply_cached_commands",
        &json!({"preview_id":v["preview_id"]}),
        &mut cache,
    )?
    else {
        panic!()
    };
    assert_eq!(new["setup"], s["setup"]);
    assert_eq!(new["title"], "new");
    let bad = json!({"scene":"s","revision":version(&s),"commands":[{"op":"set_setup","setup":view.snapshot["scene"]["setup"]}]});
    assert!(view.call(&s, "preview_commands", &bad, &mut cache).is_err());
    assert!(cache.is_none());
    Ok(())
}
