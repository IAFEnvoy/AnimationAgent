use super::*;
use std::collections::HashSet;

fn subtree(objects: &[V], root: &str) -> Vec<usize> {
    let mut children = HashMap::<&str, Vec<usize>>::new();
    for (i, o) in objects.iter().enumerate() {
        children.entry(st(o, "parentId")).or_default().push(i);
    }
    let mut indices = Vec::new();
    if let Some(i) = objects.iter().position(|o| o["id"] == root) {
        indices.push(i);
        let mut cursor = 0;
        while cursor < indices.len() {
            let id = st(&objects[indices[cursor]], "id");
            if !id.is_empty()
                && let Some(next) = children.remove(id)
            {
                indices.extend(next.into_iter().filter(|&j| j != i));
            }
            cursor += 1;
        }
    }
    indices
}

fn label(o: &V, field: &str) -> String {
    if field == "aaTemplateLayer" {
        return st(o, field).to_owned();
    }
    st(o, field).trim().to_lowercase()
}

// Scene IDs identify edited source parts; template IDs survive a dry run's fresh UIDs.
fn key(o: &V) -> &str {
    o["aaTemplateLayer"].as_str().unwrap_or_else(|| st(o, "id"))
}

pub(super) fn transfer(
    objects: &mut [V],
    from: &str,
    to: &str,
    manual: &HashMap<String, String>,
) -> Result<V> {
    let src = subtree(objects, from);
    let dst = subtree(objects, to);
    ensure!(!src.is_empty() && !dst.is_empty(), "找不到阶段模型");
    let mut pairs = HashMap::from([(src[0], dst[0])]);
    let mut used = HashSet::from([dst[0]]);
    let mut warnings = Vec::<String>::new();
    for (a, b) in manual {
        let &i = src[1..]
            .iter()
            .find(|&&i| objects[i]["id"] == *a)
            .context("手工映射来源不属于当前模型分件")?;
        let mut targets = dst[1..].iter().filter(|&&j| key(&objects[j]) == b);
        let &j = targets.next().context("手工映射目标分件不存在")?;
        ensure!(
            targets.next().is_none() && used.insert(j),
            "手工映射目标重复：{b}"
        );
        pairs.insert(i, j);
    }
    // Resolve only one-to-one matches. Never let iteration order settle a tie.
    for field in ["aaTemplateLayer", "alias", "name"] {
        let mut candidates = HashMap::<String, Vec<usize>>::new();
        let mut sources = HashMap::<String, Vec<usize>>::new();
        for &j in &dst[1..] {
            if !used.contains(&j) {
                candidates
                    .entry(label(&objects[j], field))
                    .or_default()
                    .push(j);
            }
        }
        for &i in &src[1..] {
            if !pairs.contains_key(&i) {
                sources
                    .entry(label(&objects[i], field))
                    .or_default()
                    .push(i);
            }
        }
        for (name, rows) in sources {
            if !name.is_empty()
                && rows.len() == 1
                && let Some([j]) = candidates.get(&name).map(Vec::as_slice)
            {
                pairs.insert(rows[0], *j);
                used.insert(*j);
            }
        }
    }
    let ids = pairs
        .iter()
        .map(|(&i, &j)| {
            (
                st(&objects[i], "id").to_owned(),
                st(&objects[j], "id").to_owned(),
            )
        })
        .collect();
    let mut parts = Vec::new();
    let mut copied = 0;
    for i in src {
        let o = &objects[i];
        let target = pairs.get(&i).map(|&j| key(&objects[j]));
        parts.push(json!({"source":o["id"],"name":o["name"],"target":target,"root":o["id"]==from}));
        let Some(&j) = pairs.get(&i) else {
            warnings.push(format!(
                "分件 {}（{}）缺失或重名，请手工映射",
                st(o, "name"),
                st(o, "id")
            ));
            continue;
        };
        if !o["animations"].is_object() {
            continue;
        }
        let mut source = o.clone();
        // Preserve animations authored specifically for the destination stage.
        if let Some(existing) = objects[j]["animations"].as_object() {
            source["animations"]
                .as_object_mut()
                .unwrap()
                .retain(|k, a| {
                    let name = a["name"].as_str().filter(|s| !s.is_empty()).unwrap_or(k);
                    !existing
                        .iter()
                        .any(|(id, b)| id == name || b["name"] == name || b["id"] == name)
                });
        }
        copied += copy_layer_animations(&source, &mut objects[j], &ids, &mut warnings).0;
    }
    let targets: Vec<_> = dst[1..].iter().map(|&j|json!({"id":key(&objects[j]),"name":objects[j]["name"],"alias":objects[j]["alias"]})).collect();
    Ok(json!({"parts":parts,"targets":targets,"warnings":warnings,"copied":copied}))
}

#[test]
fn ambiguous_parts_need_correction_and_tracks_follow_it() -> Result<()> {
    let mut layers = vec![
        json!({"id":"a","animations":{"wave":{"tracks":[{"targetObjectId":"hand"}]}}}),
        json!({"id":"hand","parentId":"a","name":"手"}),
        json!({"id":"b"}),
        json!({"id":"left","parentId":"b","name":"手"}),
        json!({"id":"right","aaTemplateLayer":"R","parentId":"b","name":"手"}),
    ];
    let report = transfer(&mut layers, "a", "b", &HashMap::new())?;
    assert!(!arr(&report, "warnings").is_empty());
    assert_eq!(report["copied"], 0);
    let fix = HashMap::from([("hand".into(), "R".into())]);
    assert_eq!(transfer(&mut layers, "a", "b", &fix)?["copied"], 1);
    let anim = layers[2]["animations"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    assert_eq!(anim["tracks"][0]["targetObjectId"], "right");
    assert_eq!(transfer(&mut layers, "a", "b", &fix)?["copied"], 0);
    Ok(())
}

#[test]
fn alias_precedes_name_and_manual_targets_are_exclusive() -> Result<()> {
    let mut layers = vec![
        json!({"id":"a"}),
        json!({"id":"x","parentId":"a","alias":" Hand ","name":"左"}),
        json!({"id":"y","parentId":"a","name":"左"}),
        json!({"id":"b"}),
        json!({"id":"l","parentId":"b","name":"左"}),
        json!({"id":"r","parentId":"b","alias":"hand"}),
    ];
    let report = transfer(&mut layers, "a", "b", &HashMap::new())?;
    assert_eq!(report["parts"][1]["target"], "r");
    assert_eq!(report["parts"][2]["target"], "l");
    let conflict = HashMap::from([("x".into(), "l".into()), ("y".into(), "l".into())]);
    assert!(transfer(&mut layers, "a", "b", &conflict).is_err());
    Ok(())
}
