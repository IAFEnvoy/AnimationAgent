use super::*;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    scene: String,
    revision: String,
    scope: Scope,
    steps: Vec<Step>,
}
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Scope {
    title: bool,
    objects: Vec<String>,
    blocks: Vec<String>,
    #[serde(deserialize_with = "required_range")]
    time_range: Option<TimeRange>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TimeRange {
    start_ms: f64,
    end_ms: f64,
}

// Omission is unrestricted; an explicit null must not silently remove a limit.
fn required_range<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<TimeRange>, D::Error> {
    TimeRange::deserialize(d).map(Some)
}

impl TimeRange {
    fn check(&self, s: &V, step: &Step) -> Result<()> {
        let len = f64::from(length(s));
        ensure!(
            len.is_finite()
                && 0. <= self.start_ms
                && self.start_ms < self.end_ms
                && self.end_ms <= len,
            "时间范围必须在场景内且起点早于终点"
        );
        let Step::Commands { commands } = step else {
            bail!("无法限定动画或视频的影响时间")
        };
        for op in commands {
            let Command::Text { id, text } = op else {
                bail!("限时编辑只允许修改文本")
            };
            let blocks = arr(s, "script");
            let i = blocks
                .iter()
                .position(|b| b["id"] == *id)
                .context("找不到文本块")?;
            let b = &blocks[i];
            ensure!(
                matches!(st(b, "type"), "dialogue" | "narration")
                    && b["ttsConfig"].is_null()
                    && (b["actions"].is_null()
                        || b["actions"].as_array().is_some_and(Vec::is_empty)),
                "无法限定配音或动作的影响时间"
            );
            let start = blocks[..i].iter().map(duration).sum::<f32>();
            let end = start + duration(b);
            ensure!(
                start < end && f64::from(start) >= self.start_ms && f64::from(end) <= self.end_ms,
                "文本块未完整落入时间范围"
            );
            let mut edited = b.clone();
            edited["text"] = json!(text);
            ensure!(
                duration(&edited) == duration(b),
                "文本变更会改变时长，可能移动后续内容"
            );
        }
        Ok(())
    }
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Step {
    Commands {
        commands: Vec<Command>,
    },
    Tracks {
        object: String,
        animation: String,
        edits: Vec<V>,
    },
    Video {
        edits: Vec<V>,
    },
}

pub(super) fn specs() -> Vec<V> {
    let string = json!({"type":"string","minLength":1});
    let ids = json!({"type":"array","items":string,"maxItems":128,"uniqueItems":true});
    let entries = json!({"type":"array","minItems":1,"maxItems":128,"items":{"type":"object"}});
    let fields = json!({"scene":string,"revision":string,
        "scope":{"type":"object","additionalProperties":false,"properties":{"title":{"type":"boolean"},"objects":ids,"blocks":ids,"time_range":{"type":"object","required":["start_ms","end_ms"],"additionalProperties":false,"properties":{"start_ms":{"type":"number","minimum":0},"end_ms":{"type":"number","exclusiveMinimum":0}}}}},
        "steps":{"type":"array","minItems":1,"maxItems":32,"items":{"type":"object","required":["kind"],"additionalProperties":false,"properties":{
            "kind":{"type":"string","enum":["commands","tracks","video"]},"commands":entries,"edits":entries,"object":string,"animation":string}}}});
    let required = ["scene", "revision", "scope", "steps"];
    let mut specs = vec![];
    for project in [false, true] {
        let (mut props, mut keys, preview, apply) = if project {
            (
                json!({"project_revision":string,"plans":{"type":"array","minItems":1,"maxItems":8,"items":{"type":"object","properties":fields,"required":required,"additionalProperties":false}}}),
                vec!["project_revision", "plans"],
                "preview_project_batch",
                "apply_project_batch",
            )
        } else {
            (
                fields.clone(),
                required.to_vec(),
                "preview_scene_batch",
                "apply_scene_batch",
            )
        };
        let help = "Use explicit scope: title=true permits title, blocks lists existing text block IDs, objects lists local animation/video object IDs. Optional time_range {start_ms,end_ms} limits edits to fully contained duration-preserving text blocks without speech config or actions. Ordered steps: commands(commands: title/text only), tracks(object,animation,edits), video(edits). Max 128 edits per scene. No whole setup/script replacements.";
        let target = if project {
            "1-8 distinct scene plans with project_revision from diagnose_project"
        } else {
            "one revision-bound scene"
        };
        specs.push(tool(
            preview,
            &format!("Dry run {target}. {help} Returns diff and preview_id; no write."),
            props.clone(),
            &keys,
        ));
        props["preview_id"] = string.clone();
        keys.push("preview_id");
        specs.push(tool(apply,&format!("Atomically apply {target}. Repeat exactly the {preview} arguments plus preview_id. {help}"),props,&keys));
    }
    specs
}

fn allow(list: &[String], items: &[V]) -> Result<()> {
    let mut seen = HashSet::new();
    ensure!(list.len() <= 128, "范围过大");
    for key in list {
        ensure!(
            !key.trim().is_empty()
                && seen.insert(key)
                && items.iter().filter(|v| v["id"] == *key).count() == 1,
            "范围内 ID 缺失、重复或不存在：{key}"
        );
    }
    Ok(())
}
fn candidate(s: &V, plan: Plan) -> Result<V> {
    ensure!(
        id(s)? == plan.scene && version(s) == plan.revision,
        "场景或版本不匹配"
    );
    ensure!((1..=32).contains(&plan.steps.len()), "每场景需要 1–32 步");
    let scope = plan.scope;
    allow(&scope.objects, arr(&s["setup"], "objects"))?;
    allow(&scope.blocks, arr(s, "script"))?;
    let mut next = s.clone();
    let mut count = 0;
    for (i, step) in plan.steps.into_iter().enumerate() {
        count += match &step {
            Step::Commands { commands } => commands.len(),
            Step::Tracks { edits, .. } | Step::Video { edits } => edits.len(),
        };
        ensure!(count <= 128, "每场景最多 128 项编辑");
        if let Some(range) = &scope.time_range {
            range
                .check(&next, &step)
                .with_context(|| format!("第 {} 步超出时间范围", i + 1))?;
        }
        let result = match step {
            Step::Commands { commands } => {
                for op in &commands {
                    ensure!(
                        match op {
                            Command::Title { .. } => scope.title,
                            Command::Text { id, .. } => scope.blocks.contains(id),
                            _ => false,
                        },
                        "第 {} 步命令超出范围",
                        i + 1
                    );
                }
                apply(&next, commands)
            }
            Step::Tracks {
                object,
                animation,
                edits,
            } => {
                ensure!(
                    scope.objects.contains(&object),
                    "第 {} 步轨道对象超出范围",
                    i + 1
                );
                tracks::apply(
                    &next,
                    &json!({"scene":plan.scene,"revision":version(&next),"object":object,"animation":animation,"edits":edits}),
                )
            }
            Step::Video { edits } => {
                ensure!(
                    edits
                        .iter()
                        .all(|e| scope.objects.iter().any(|k| e["object"] == *k)),
                    "第 {} 步视频对象超出范围",
                    i + 1
                );
                tracks::video::arrange(
                    &next,
                    &json!({"scene":plan.scene,"revision":version(&next),"edits":edits}),
                )
            }
        };
        next = result.with_context(|| format!("第 {} 步失败", i + 1))?;
    }
    ensure!(next != *s, "批次没有产生变更");
    crate::editor::validate(&next)?;
    Ok(next)
}

// A preview receipt is an optimistic concurrency check, not an authorization token.
// Always repeat validation and scope checks inside the write transaction.
fn receipt(args: &V, write: bool) -> Result<(V, String)> {
    let mut body = args.clone();
    let supplied = body
        .as_object_mut()
        .context("参数必须为对象")?
        .remove("preview_id");
    let key = version(&body);
    ensure!(
        if write {
            supplied.as_ref().and_then(V::as_str) == Some(key.as_str())
        } else {
            supplied.is_none()
        },
        "请使用相同参数重新预览"
    );
    Ok((body, key))
}

pub(in crate::automation::mcp) fn scene_batch(s: &V, args: &V, write: bool) -> Result<Outcome> {
    let (body, key) = receipt(args, write)?;
    let after = candidate(s, serde_json::from_value(body)?)?;
    if write {
        return Ok(Outcome::Write(after));
    }
    let mut diff = quality::preview(s, &after)?;
    diff["preview_id"] = json!(key);
    diff["committed"] = json!(false);
    Ok(Outcome::Read(diff))
}

pub(in crate::automation::mcp) fn project_batch(p: &mut V, args: &V, write: bool) -> Result<V> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Request {
        project_revision: String,
        plans: Vec<Plan>,
    }
    let (body, key) = receipt(args, write)?;
    let req: Request = serde_json::from_value(body)?;
    tracks::check_project_revision(p, &req.project_revision)?;
    ensure!((1..=8).contains(&req.plans.len()), "每批 1–8 个场景");
    let mut seen = HashSet::new();
    let mut changes = vec![];
    let mut summaries = vec![];
    for plan in req.plans {
        ensure!(seen.insert(plan.scene.clone()), "批次场景重复");
        let (ei, si) = tracks::scene_position(p, &plan.scene)?;
        let before = &p["episodes"][ei]["scenes"][si];
        let after = candidate(before, plan)?;
        summaries.push(if write {
            json!({"scene":after["id"],"revision":version(&after)})
        } else {
            quality::preview(before, &after)?
        });
        changes.push((ei, si, after));
    }
    if write {
        for (ei, si, after) in changes {
            p["episodes"][ei]["scenes"][si] = after;
        }
    }
    Ok(
        json!({"committed":write,"preview_id":key,"project_revision":tracks::project_revision(p),"scenes":summaries}),
    )
}
