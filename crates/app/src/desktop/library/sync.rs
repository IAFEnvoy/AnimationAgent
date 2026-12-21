use super::*;
use crate::{document::object, project::cast::copy_layer_animations};
use std::collections::{HashMap, HashSet};

pub(super) fn part_name(layer: &V) -> &str {
    let alias = st(layer, "alias").trim();
    if alias.is_empty() {
        st(layer, "name").trim()
    } else {
        alias
    }
}

pub(super) struct Plan {
    pub result: V,
    pub matched: Vec<String>,
    pub source_only: Vec<String>,
    pub target_only: Vec<String>,
    pub skipped: Vec<String>,
    pub replaced: usize,
    pub copied: usize,
    pub old_groups: usize,
}

pub(super) fn validate(template: &V) -> Result<()> {
    let objects = arr(template, "objects");
    let root = st(template, "rootCompositeId");
    let mut ids = HashSet::new();
    ensure!(
        !root.is_empty()
            && objects
                .iter()
                .any(|o| o["id"] == root && st(o, "parentId").is_empty()),
        "人物缺少有效根图层"
    );
    for o in objects {
        ensure!(
            !st(o, "id").is_empty() && ids.insert(st(o, "id")) && within(objects, o, root),
            "人物图层 ID 重复或层级断开"
        );
        ensure!(
            o["id"] == root
                || objects
                    .iter()
                    .any(|p| p["id"] == o["parentId"] && p["type"] == "composite"),
            "人物子层的父级不是组合"
        );
    }
    Ok(())
}

pub(super) fn plan(source: &V, target: &V, structure: bool) -> Result<Plan> {
    validate(source)?;
    validate(target)?;
    let src = arr(source, "objects");
    let dst = arr(target, "objects");
    let sr = st(source, "rootCompositeId");
    let dr = st(target, "rootCompositeId");
    let source_root = src.iter().find(|o| o["id"] == sr).unwrap();
    let target_root = dst.iter().find(|o| o["id"] == dr).unwrap();
    if structure {
        ensure!(
            source_root["type"] == "composite",
            "复制骨架需要组合类型的来源根图层"
        );
    }
    let new_root = if structure && target_root["type"] != "composite" {
        uid()
    } else {
        dr.into()
    };
    let mut plan = Plan {
        result: target.clone(),
        matched: vec![],
        source_only: vec![],
        target_only: vec![],
        skipped: vec![],
        replaced: 0,
        copied: 0,
        old_groups: 0,
    };
    let mut ids: HashMap<String, String> = HashMap::new();
    let mut used = HashSet::new();
    for a in src {
        let id = st(a, "id");
        let name = part_name(a);
        let same = |o: &&V| part_name(o).eq_ignore_ascii_case(name) && o["type"] == a["type"];
        if id == sr && (structure || a["type"] == target_root["type"]) {
            ids.insert(id.into(), new_root.clone());
            used.insert(new_root.clone());
            plan.matched.push(format!(
                "根：{} → {}",
                st(a, "name"),
                st(target_root, "name")
            ));
        } else if id == sr {
            plan.source_only
                .push(format!("根：{name}（根图层类型不同）"));
        } else if structure && a["type"] == "composite" {
            ids.insert(id.into(), uid());
            plan.matched.push(format!("骨架：{name} → 新组合"));
        } else {
            let candidates = dst
                .iter()
                .filter(|o| {
                    (o["id"] != dr || target_root["type"] != "composite" && sr != id && structure)
                        && same(o)
                })
                .collect::<Vec<_>>();
            let unique = !name.is_empty() && src.iter().filter(same).count() == 1;
            if let [b] = &candidates[..]
                && unique
            {
                let bid = st(b, "id");
                ids.insert(id.into(), bid.into());
                used.insert(bid.to_owned());
                plan.matched.push(format!("{name} → {}", st(b, "name")));
            } else {
                plan.source_only.push(format!(
                    "{name}（{}）",
                    if candidates.is_empty() {
                        "无同名同类型部件"
                    } else {
                        "名称为空或有歧义"
                    }
                ));
            }
        }
    }
    for b in dst
        .iter()
        .filter(|b| !used.contains(st(b, "id")) && (!structure || b["type"] != "composite"))
    {
        plan.target_only.push(part_name(b).into());
    }
    let mut objects = if structure {
        plan.old_groups = dst.iter().filter(|o| o["type"] == "composite").count();
        plan.replaced = dst.iter().map(animation_count).sum();
        let mut groups = Vec::new();
        for a in src.iter().filter(|a| a["type"] == "composite") {
            let id = st(a, "id");
            let mut b = if id == sr && target_root["type"] == "composite" {
                target_root.clone()
            } else {
                object("composite", st(a, "name"), 0., 0.)
            };
            b["id"] = json!(ids[id]);
            if id != sr {
                b["parentId"] = json!(ids[st(a, "parentId")]);
                for field in [
                    "x",
                    "y",
                    "scaleX",
                    "scaleY",
                    "rotation",
                    "flipX",
                    "aaShearX",
                    "transformOriginX",
                    "transformOriginY",
                    "zIndex",
                    "alias",
                    "compositeMode",
                    "compositeLocked",
                ] {
                    if let Some(value) = a.get(field) {
                        b[field] = value.clone();
                    }
                }
            }
            for key in ["childIds", "renderChain"] {
                b[key] = json!([]);
            }
            for key in ["animations", "initialAnimations"] {
                b.as_object_mut().unwrap().remove(key);
            }
            groups.push(b);
        }
        for (i, part) in dst
            .iter()
            .enumerate()
            .filter(|(_, b)| b["type"] != "composite")
        {
            let id = st(part, "id");
            let a = src
                .iter()
                .find(|a| ids.get(st(a, "id")).is_some_and(|mapped| mapped == id));
            let parent = a
                .and_then(|a| ids.get(st(a, "parentId")))
                .unwrap_or(&new_root);
            let parent_index = groups
                .iter()
                .position(|g| g["id"] == *parent)
                .context("复制骨架缺少父级")?;
            let world = world_transform(&groups, parent_index);
            ensure!(
                (world.0 * world.4 - world.1 * world.3).abs() >= 1e-14,
                "目标骨架含不可逆变换"
            );
            let mut b = part.clone();
            b["parentId"] = json!(parent);
            world.inv().mul(world_transform(dst, i)).apply_to(&mut b);
            for key in ["animations", "initialAnimations"] {
                b.as_object_mut().unwrap().remove(key);
            }
            groups.push(b);
        }
        let reverse: HashMap<_, _> = ids.iter().map(|(a, b)| (b.as_str(), a.as_str())).collect();
        let children = groups.clone();
        for group in groups.iter_mut().filter(|o| o["type"] == "composite") {
            let a = src
                .iter()
                .find(|o| o["id"] == reverse[st(group, "id")])
                .unwrap();
            let mut chain = children
                .iter()
                .filter(|b| b["parentId"] == group["id"])
                .collect::<Vec<_>>();
            chain.sort_by_key(|b| {
                let old = reverse.get(st(b, "id")).copied().unwrap_or("");
                arr(a, "renderChain")
                    .iter()
                    .position(|id| id == old)
                    .or_else(|| {
                        arr(a, "childIds")
                            .iter()
                            .position(|id| id == old)
                            .map(|i| i + arr(a, "renderChain").len())
                    })
                    .unwrap_or(usize::MAX)
            });
            let chain = json!(chain.iter().map(|o| &o["id"]).collect::<Vec<_>>());
            group["childIds"] = chain.clone();
            group["renderChain"] = chain;
        }
        groups
    } else {
        dst.to_vec()
    };
    for a in src {
        if animation_count(a) == 0 {
            continue;
        }
        let Some(id) = ids.get(st(a, "id")) else {
            plan.skipped.push(format!(
                "{}：未匹配，跳过 {} 个动画",
                part_name(a),
                animation_count(a)
            ));
            continue;
        };
        let b = objects.iter_mut().find(|o| o["id"] == *id).unwrap();
        let (count, replaced) = copy_layer_animations(a, b, &ids, &mut plan.skipped);
        plan.copied += count;
        plan.replaced += replaced;
    }
    if structure {
        plan.result["rootCompositeId"] = json!(new_root);
        plan.result["renderChain"] = json!([new_root]);
    }
    plan.result["objects"] = json!(objects);
    Ok(plan)
}

fn animation_count(o: &V) -> usize {
    o["animations"].as_object().map_or(0, |m| m.len())
}

#[test]
fn sync_preserves_target_art_and_reports_ambiguity_and_tracks() -> Result<()> {
    let source = json!({"rootCompositeId":"s","objects":[
        {"id":"s","type":"composite","renderChain":["g"],"animations":{"wave":{"name":"挥手","tracks":[{"targetObjectId":"hand"},{"targetObjectId":"hat"},{"targetObjectId":"_self"}]},"missing":{"name":"帽子","tracks":[{"targetObjectId":"hat"}]}},"initialAnimations":[{"name":"wave"},{"name":"帽子"}]},
        {"id":"g","parentId":"s","type":"composite","x":120,"renderChain":["hand","hat"]},
        {"id":"hand","parentId":"g","type":"symbol","alias":"手"},
        {"id":"hat","parentId":"g","type":"symbol","alias":"帽"}]});
    let target = json!({"rootCompositeId":"t","objects":[{"id":"t","type":"composite","x":20,"animations":{"old":{"name":"挥手","id":"old","tracks":[]},"keep":{"name":"保留","tracks":[]}},"initialAnimations":[{"name":"old"},{"name":"保留"}]},
        {"id":"h","parentId":"t","type":"symbol","alias":"手","x":18,"refId":"art"},
        {"id":"x","parentId":"t","type":"symbol","alias":"帽"},{"id":"y","parentId":"t","type":"symbol","alias":"帽"}]});
    let p = plan(&source, &target, true)?;
    assert_eq!(p.copied, 1);
    assert!(!p.skipped.is_empty());
    assert!(p.source_only[0].contains("歧义"));
    assert_eq!(p.target_only.len(), 2);
    let objects = arr(&p.result, "objects");
    let h = objects.iter().position(|o| o["id"] == "h").unwrap();
    assert_eq!(objects[h]["refId"], "art");
    assert_eq!(world_transform(objects, h).xy(0., 0.), [38., 0.]);
    let anim = objects[0]["animations"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    assert_eq!(
        anim["tracks"],
        json!([{"targetObjectId":"h"},{"targetObjectId":"_self"}])
    );
    assert_eq!(objects[0]["initialAnimations"], json!([{"name":"挥手"}]));
    let motion = plan(&source, &target, false)?;
    assert_eq!(motion.replaced, 1);
    assert_eq!(motion.result["objects"][1]["parentId"], "t");
    assert_eq!(
        motion.result["objects"][0]["animations"]["keep"]["name"],
        "保留"
    );
    assert!(motion.result["objects"][0]["animations"]["old"].is_null());
    assert_eq!(
        motion.result["objects"][0]["initialAnimations"],
        json!([{"name":"保留"},{"name":"挥手"}])
    );
    Ok(())
}
