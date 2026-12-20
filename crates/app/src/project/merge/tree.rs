use super::*;
use serde_json::Map;

fn digest(v: &V) -> String {
    format!("{:x}", Sha256::digest(xml::encode(v)))
}
fn keyed(role: &str, v: &V) -> bool {
    matches!(
        role,
        "episodes"
            | "scenes"
            | "props"
            | "backgrounds"
            | "musics"
            | "sounds"
            | "actors"
            | "sceneTemplates"
            | "compositeCharacters"
            | "customPresetAnimations"
    ) && v
        .as_array()
        .is_some_and(|a| a.iter().all(|item| editor::id(item).is_ok()))
}
fn record(role: &str) -> bool {
    matches!(
        role,
        "project" | "episode" | "assets" | "expressions" | "meta"
    )
}
fn child(role: &str) -> &str {
    if role == "episodes" {
        "episode"
    } else {
        "item"
    }
}
pub(super) fn snapshot(v: &V, role: &str) -> V {
    let mut result = json!({"digest":digest(v)});
    if record(role)
        && let Some(map) = v.as_object()
    {
        result["fields"] = V::Object(
            map.iter()
                .map(|(k, x)| (k.clone(), snapshot(x, k)))
                .collect(),
        );
    } else if keyed(role, v) {
        let a = v.as_array().unwrap();
        result["order"] = V::Array(a.iter().map(|x| x["id"].clone()).collect());
        result["items"] = V::Object(
            a.iter()
                .map(|x| (editor::id(x).unwrap().to_owned(), snapshot(x, child(role))))
                .collect(),
        );
    }
    result
}
fn description(v: Option<&V>) -> String {
    let Some(v) = v else {
        return "已删除".into();
    };
    if let Some(s) = v["script"].as_array() {
        let title = v["title"].as_str().unwrap_or("未命名");
        let count = v["setup"]["objects"].as_array().map_or(0, Vec::len);
        let excerpt = s
            .iter()
            .filter_map(|x| x["text"].as_str())
            .collect::<Vec<_>>()
            .join(" ");
        return format!(
            "《{title}》 · {count} 个对象 · {} 段剧本\n{}",
            s.len(),
            excerpt.chars().take(160).collect::<String>()
        );
    }
    if let Some(name) = v["name"].as_str() {
        return format!("{name} · 版本 {}", &digest(v)[..10]);
    }
    v.to_string().chars().take(160).collect()
}
fn order(
    base: &V,
    a: &[String],
    b: &[String],
    label: &str,
    choose: &mut impl FnMut(Conflict) -> Result<bool>,
) -> Result<Vec<String>> {
    let old: Vec<_> = base
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(V::as_str)
        .map(str::to_owned)
        .collect();
    let common = |list: &[String]| {
        list.iter()
            .filter(|id| a.contains(id) && b.contains(id) && old.contains(id))
            .cloned()
            .collect::<Vec<_>>()
    };
    let (l, r, o) = (common(a), common(b), common(&old));
    let remote = if l != r && l != o && r != o {
        choose(Conflict {
            kind: format!("{label} · 排列顺序"),
            local: l.join(" → "),
            incoming: r.join(" → "),
        })?
    } else {
        l == o && r != o
    };
    let (mut result, other) = if remote {
        (b.to_vec(), a)
    } else {
        (a.to_vec(), b)
    };
    for (idx, key) in other.iter().enumerate() {
        if !result.contains(key) {
            let before = other[idx + 1..]
                .iter()
                .find_map(|k| result.iter().position(|s| s == k))
                .unwrap_or(result.len());
            result.insert(before, key.clone());
        }
    }
    Ok(result)
}

pub(super) fn combine(
    base: &V,
    a: Option<&V>,
    b: Option<&V>,
    role: &str,
    label: &str,
    choose: &mut impl FnMut(Conflict) -> Result<bool>,
) -> Result<Option<V>> {
    let unchanged = |v: Option<&V>| match v {
        None => base.is_null(),
        Some(x) => base["digest"] == digest(x),
    };
    if a == b || unchanged(b) {
        return Ok(a.cloned());
    }
    if unchanged(a) {
        return Ok(b.cloned());
    }
    if let (Some(l), Some(r)) = (a, b) {
        if matches!(role, "modifiedAt" | "updatedAt")
            && let (Some(x), Some(y)) = (l.as_u64(), r.as_u64())
        {
            return Ok(Some(json!(x.max(y))));
        }
        if record(role)
            && let (Some(left), Some(right)) = (l.as_object(), r.as_object())
        {
            let mut out = Map::new();
            for k in left.keys().chain(right.keys()).collect::<BTreeSet<_>>() {
                if let Some(v) = combine(
                    &base["fields"][k],
                    left.get(k),
                    right.get(k),
                    k,
                    &format!("{label} / {k}"),
                    choose,
                )? {
                    out.insert(k.clone(), v);
                }
            }
            return Ok(Some(V::Object(out)));
        }
        if keyed(role, l) && keyed(role, r) && (base.is_null() || base["items"].is_object()) {
            let left = l.as_array().unwrap();
            let right = r.as_array().unwrap();
            let ids = |items: &[V]| {
                items
                    .iter()
                    .map(|x| editor::id(x).unwrap().to_owned())
                    .collect::<Vec<_>>()
            };
            let (la, ra) = (ids(left), ids(right));
            for keys in [&la, &ra] {
                ensure!(
                    keys.iter().collect::<BTreeSet<_>>().len() == keys.len(),
                    "重复 ID {label}"
                );
            }
            let mut out = vec![];
            for k in order(&base["order"], &la, &ra, label, choose)? {
                let lv = left.iter().find(|x| x["id"] == k);
                let rv = right.iter().find(|x| x["id"] == k);
                let title = if role == "scenes" {
                    format!("场景 {k}")
                } else {
                    format!("{label} / {k}")
                };
                if let Some(v) = combine(&base["items"][&k], lv, rv, child(role), &title, choose)? {
                    out.push(v);
                }
            }
            return Ok(Some(V::Array(out)));
        }
    }
    let mut local = description(a);
    let mut incoming = description(b);
    if let (Some(x), Some(y)) = (a, b) {
        let mut lines = Vec::new();
        differences(x, y, "", &mut lines);
        for (key, l, r) in lines {
            local.push_str(&format!("\n{key}   {l}"));
            incoming.push_str(&format!("\n{key}   {r}"));
        }
    }
    let incoming = choose(Conflict {
        kind: label.to_owned(),
        local,
        incoming,
    })?;
    Ok(if incoming { b } else { a }.cloned())
}

// Keep a library entry if a retained scene still depends on it after a concurrent deletion.
pub(super) fn restore_dependencies(out: &mut V, local: &V, remote: &V) -> Result<()> {
    fn collect(v: &V, keys: &mut BTreeSet<String>) {
        match v {
            V::Object(m) => {
                for (k, x) in m {
                    if matches!(
                        k.as_str(),
                        "refId"
                            | "assetId"
                            | "actorId"
                            | "characterId"
                            | "expression"
                            | "expressionId"
                            | "musicId"
                            | "soundId"
                    ) && let Some(s) = x.as_str()
                    {
                        keys.insert(s.to_owned());
                    } else {
                        collect(x, keys)
                    }
                }
            }
            V::Array(a) => {
                for x in a {
                    collect(x, keys)
                }
            }
            _ => {}
        }
    }
    let mut used = BTreeSet::new();
    collect(&out["episodes"], &mut used);
    for group in ["actors", "compositeCharacters", "sceneTemplates"] {
        collect(&out[group], &mut used);
        for project in [local, remote] {
            for item in crate::timeline::arr(project, group) {
                if editor::id(item).is_ok_and(|id| used.contains(id)) {
                    collect(item, &mut used);
                }
            }
        }
    }
    for p in [local, remote] {
        for group in [
            "props",
            "backgrounds",
            "sounds",
            "musics",
            "actors",
            "compositeCharacters",
        ] {
            let direct = matches!(group, "actors" | "compositeCharacters");
            let source = if direct {
                &p[group]
            } else {
                &p["assets"][group]
            };
            for item in source.as_array().into_iter().flatten() {
                if let Ok(id) = editor::id(item)
                    && used.contains(id)
                {
                    let parent = if direct {
                        &mut *out
                    } else {
                        &mut out["assets"]
                    };
                    if !parent[group]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|v| v["id"] == id))
                    {
                        super::super::document::push(parent, group, item.clone());
                    }
                }
            }
        }
        for id in &used {
            if out["expressions"][id].is_null() && !p["expressions"][id].is_null() {
                out["expressions"][id] = p["expressions"][id].clone();
            }
        }
    }
    Ok(())
}

// Bound the preview so that long scripts do not push the decision buttons off screen.
fn differences(l: &V, r: &V, path: &str, lines: &mut Vec<(String, String, String)>) {
    if lines.len() >= 4 || l == r {
        return;
    }
    match (l, r) {
        (V::Object(a), V::Object(b)) => {
            for k in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
                differences(&l[k], &r[k], &format!("{path}/{k}"), lines);
            }
        }
        (V::Array(a), V::Array(b)) => {
            for i in 0..a.len().max(b.len()) {
                differences(&l[i], &r[i], &format!("{path}[{i}]"), lines);
                if lines.len() >= 4 {
                    break;
                }
            }
        }
        _ => {
            let short = |v: &V| v.to_string().chars().take(48).collect();
            lines.push((path.to_owned(), short(l), short(r)));
        }
    }
}
