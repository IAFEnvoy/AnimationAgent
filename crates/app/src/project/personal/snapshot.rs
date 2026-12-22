use super::*;
pub(super) const FIELDS: [&str; 9] = [
    "props",
    "backgrounds",
    "sounds",
    "musics",
    "expressions",
    "actors",
    "compositeCharacters",
    "sceneTemplates",
    "customPresetAnimations",
];
fn reference(k: &str) -> bool {
    matches!(
        k,
        "refId"
            | "assetId"
            | "defaultRefId"
            | "characterId"
            | "templateId"
            | "expression"
            | "actorId"
            | "presetId"
            | "expressionId"
            | "backgroundId"
    )
}
pub(super) fn refs(v: &mut V, f: &mut impl FnMut(&str, &mut String) -> Result<()>) -> Result<()> {
    match v {
        V::Object(o) => {
            for (k, val) in o {
                if reference(k)
                    && let V::String(s) = val
                    && !s.is_empty()
                {
                    f(k, s)?
                } else {
                    refs(val, f)?
                }
            }
        }
        V::Array(a) => {
            for val in a {
                refs(val, f)?
            }
        }
        _ => {}
    }
    Ok(())
}
fn clean(v: &mut V) {
    match v {
        V::Object(o) => {
            o.retain(|k, _| {
                !matches!(
                    k.to_ascii_lowercase().as_str(),
                    "aalibrarysource"
                        | "voice"
                        | "apikey"
                        | "api_key"
                        | "token"
                        | "authorization"
                        | "endpoint"
                        | "password"
                        | "secret"
                        | "provider"
                        | "chat"
                        | "sourcepath"
                        | "originalpath"
                        | "script"
                        | "dialogue"
                        | "audiopath"
                        | "timingaudiopath"
                        | "aasubtitlecues"
                        | "recording"
                )
            });
            for val in o.values_mut() {
                clean(val)
            }
        }
        V::Array(a) => a.iter_mut().for_each(clean),
        _ => {}
    }
}
fn skeleton(p: &V) -> V {
    let mut base = json!({"meta":{},"narrator":{"voice":{}},"episodes":[],"assets":{"props":[],"backgrounds":[],"sounds":[],"musics":[]},"actors":[],"compositeCharacters":[],"sceneTemplates":[],"expressions":{},"customPresetAnimations":[]});
    for k in ["version", "resolution", "fps", "aaVideo", "aaSubtitles"] {
        if let Some(v) = p["meta"].get(k) {
            base["meta"][k] = v.clone()
        }
    }
    for (i, ep) in arr(p, "episodes").iter().enumerate() {
        let mut e = super::super::editor::episode(&uid(), i + 1);
        e["scenes"] = json!([]);
        for s in arr(ep, "scenes") {
            let mut scene = super::super::editor::blank(&uid(), "场景");
            for key in ["setup", "aaSubtitles"] {
                if let Some(v) = s.get(key) {
                    scene[key] = v.clone()
                }
            }
            if let Some(objects) = scene["setup"]["objects"].as_array_mut() {
                objects.retain(|o| o["type"] != "audio");
                for o in objects {
                    if o["type"] == "text" {
                        o["content"] = json!("");
                        o["text"] = json!("")
                    }
                }
            }
            push(&mut e, "scenes", scene)
        }
        push(&mut base, "episodes", e)
    }
    base
}
pub fn capture(p: &V, kind: &str, key: &str) -> Result<V> {
    let mut catalog = BTreeMap::new();
    for field in FIELDS {
        let source = if FIELDS[..4].contains(&field) {
            &p["assets"]
        } else {
            p
        };
        if field == "expressions" {
            if let Some(map) = source[field].as_object() {
                for (id, item) in map {
                    catalog.insert(id.as_str(), (field, item));
                }
            }
        } else {
            for item in arr(source, field) {
                let id = st(item, "id");
                if !id.is_empty() {
                    ensure!(
                        catalog.insert(id, (field, item)).is_none(),
                        "重复素材 ID：{id}"
                    )
                }
            }
        }
    }
    let mut pending = BTreeSet::new();
    let mut data = json!({"entries":[]});
    let mut tags = String::new();
    let title = if kind == "project" {
        data["base"] = skeleton(p);
        clean(&mut data["base"]);
        for ep in data["base"]["episodes"].as_array_mut().unwrap() {
            for sc in ep["scenes"].as_array_mut().unwrap() {
                sc["script"] = json!([])
            }
        }
        refs(&mut data["base"], &mut |_, s| {
            pending.insert(s.clone());
            Ok(())
        })?;
        for (id, (field, _)) in &catalog {
            if *field == "actors" {
                pending.insert(id.to_string());
            }
        }
        st(&p["meta"], "name")
    } else {
        let (field, item) = catalog.get(key).context("素材已移除")?;
        ensure!(*field == kind, "素材类别不匹配");
        pending.insert(key.to_owned());
        tags = arr(item, "tags")
            .iter()
            .filter_map(V::as_str)
            .collect::<Vec<_>>()
            .join(" ");
        st(item, "name")
    };
    let mut visited = BTreeSet::new();
    while let Some(id) = pending.pop_first() {
        if !visited.insert(id.clone()) {
            continue;
        }
        let (field, item) = catalog
            .get(id.as_str())
            .with_context(|| format!("缺失依赖：{id}"))?;
        let mut item = (*item).clone();
        item["id"] = json!(id);
        clean(&mut item);
        refs(&mut item, &mut |k, s| {
            if k != "expression" || catalog.contains_key(s.as_str()) {
                pending.insert(s.clone());
            }
            Ok(())
        })?;
        push(&mut data, "entries", json!({"kind":field,"item":item}));
    }
    Ok(
        json!({"schema":1,"title":if title.is_empty(){"未命名"}else{title},"tags":tags,"kind":kind,"key":key,"data":data}),
    )
}
pub(super) fn merge(mut m: V, p: &mut V) -> Result<V> {
    ensure!(m["schema"] == 1, "不支持的库版本");
    let project = m["kind"] == "project";
    ensure!(project == p.is_null(), "工程模板仅用于新建工程");
    let group = m["replaceGroup"]
        .as_str()
        .map(String::from)
        .unwrap_or_else(uid);
    let prior = if m["replaceGroup"].is_string() {
        update::bindings(p, &m, &group)?
    } else {
        BTreeMap::new()
    };
    let mut ids = BTreeMap::new();
    for e in arr(&m["data"], "entries") {
        let id = st(&e["item"], "id");
        ensure!(
            !id.is_empty()
                && FIELDS.contains(&st(e, "kind"))
                && ids
                    .insert(id.to_owned(), prior.get(id).cloned().unwrap_or_else(uid))
                    .is_none(),
            "无效条目"
        );
    }
    refs(&mut m["data"], &mut |k, s| {
        if let Some(next) = ids.get(s) {
            *s = next.clone()
        } else {
            ensure!(k == "expression", "依赖未解析")
        };
        Ok(())
    })?;
    let mut next = if project {
        m["data"]["base"].take()
    } else {
        p.clone()
    };
    let mut root = V::Null;
    for entry in arr(&m["data"], "entries") {
        let field = st(entry, "kind");
        let mut item = entry["item"].clone();
        let old = st(&item, "id").to_owned();
        let new = &ids[&old];
        item["id"] = json!(new);
        if !project {
            update::mark(&mut item, &m["source"], &group, &old, old == m["key"]);
        }
        if old == m["key"] {
            root = item.clone()
        }
        if field == "expressions" {
            next[field][new] = item
        } else if prior.contains_key(&old) {
            let owner = if FIELDS[..4].contains(&field) {
                &mut next["assets"]
            } else {
                &mut next
            };
            let slot = owner[field]
                .as_array_mut()
                .and_then(|a| a.iter_mut().find(|v| v["id"] == *new))
                .context("本地素材已移除")?;
            *slot = item;
        } else if FIELDS[..4].contains(&field) {
            push(&mut next["assets"], field, item)
        } else {
            push(&mut next, field, item)
        }
    }
    ensure!(project || !root.is_null(), "未找到主素材");
    *p = next;
    Ok(root)
}
