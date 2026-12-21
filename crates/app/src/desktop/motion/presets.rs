use super::*;

pub(super) const SKIP: &str = "<skip-optional>";

pub(super) fn auto_target<'a>(
    objects: &'a [V],
    root: &'a str,
    expected: &V,
) -> Result<Option<&'a str>> {
    for candidate in std::iter::once(st(expected, "recommendedName"))
        .chain(arr(expected, "fallbackNames").iter().filter_map(V::as_str))
    {
        if candidate == "_self" {
            return Ok(Some(root));
        }
        if candidate.is_empty() {
            continue;
        }
        for field in ["alias", "name"] {
            let mut matches = objects
                .iter()
                .filter(|o| o[field] == candidate && within(objects, o, root));
            if let Some(o) = matches.next() {
                ensure!(
                    matches.next().is_none(),
                    "部件「{candidate}」重名，请手动选择目标"
                );
                return Ok(Some(st(o, "id")));
            }
        }
    }
    Ok(None)
}

pub(super) fn bind_mapped(
    objects: &[V],
    root: &str,
    preset: &V,
    overrides: &HashMap<String, String>,
) -> Result<V> {
    ensure!(objects.iter().any(|o| o["id"] == root), "先选择角色或组合");
    let mut targets = HashMap::new();
    for expected in arr(preset, "expectedTargets") {
        let key = st(expected, "key");
        let optional = expected["optional"] == true;
        let found = match overrides.get(key).map(String::as_str) {
            Some(SKIP) => {
                ensure!(optional, "必需的部件不能跳过");
                None
            }
            Some(id) => {
                let id = if id == "_self" { root } else { id };
                ensure!(
                    objects
                        .iter()
                        .any(|o| o["id"] == id && within(objects, o, root)),
                    "映射目标不在当前角色子树"
                );
                Some(id)
            }
            None => auto_target(objects, root, expected)?,
        };
        ensure!(
            found.is_some() || optional,
            "缺少角色部件「{}」",
            st(expected, "recommendedName")
        );
        ensure!(targets.insert(key, found).is_none(), "预设目标键重复");
    }
    let mut tracks = vec![];
    for group in arr(preset, "targetTracks") {
        let Some(id) = targets
            .get(st(group, "targetKey"))
            .context("模板轨道没有对应的目标定义")?
        else {
            continue;
        };
        for mut t in arr(group, "tracks").iter().cloned() {
            ensure!(t.is_object(), "无效轨道");
            t["targetObjectId"] = json!(if *id == root { "_self" } else { *id });
            tracks.push(t);
        }
    }
    ensure!(!tracks.is_empty(), "没有可用轨道");
    let mut anim = definition(st(preset, "name"), tracks);
    for field in ["duration", "loop", "fillMode"] {
        if let Some(v) = preset.get(field) {
            anim[field] = v.clone()
        }
    }
    Ok(anim)
}

pub(super) fn collisions(owner: &V, field: &str, name: &str) -> Vec<String> {
    match field {
        "animations" => owner[field]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, a)| a["name"] == name)
            .map(|(k, _)| k.clone())
            .collect(),
        _ => owner
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .filter(|(_, a)| a["name"] == name)
            .map(|(i, _)| i.to_string())
            .collect(),
    }
}

pub(super) fn install(owner: &mut V, mut anim: V, overwrite: bool) -> Result<String> {
    let name = st(&anim, "name").to_owned();
    let collisions = collisions(owner, "animations", &name);
    let id = match collisions.as_slice() {
        [] => {
            push(
                owner,
                "initialAnimations",
                json!({"name": name, "loop": anim["loop"] == true}),
            );
            st(&anim, "id").to_owned()
        }
        [key] if overwrite => {
            let old = &owner["animations"][key];
            for field in ["id", "createdAt"] {
                if let Some(v) = old.get(field) {
                    anim[field] = v.clone();
                }
            }
            for start in super::draft::starts_mut(owner)
                .iter_mut()
                .filter(|v| v["name"] == name)
            {
                start["loop"] = json!(anim["loop"] == true);
            }
            key.clone()
        }
        _ => anyhow::bail!("请确认唯一的同名动画后再覆盖"),
    };
    owner["animations"][&id] = anim;
    Ok(id)
}

pub(super) fn save(presets: &mut V, mut value: V, overwrite: bool) -> Result<()> {
    let matched = collisions(presets, "", st(&value, "name"));
    match matched.as_slice() {
        [] => {
            if !presets.is_array() {
                *presets = json!([]);
            }
            presets.as_array_mut().unwrap().push(value);
        }
        [index] if overwrite => {
            let index: usize = index.parse()?;
            value["id"] = presets[index]["id"].clone();
            presets[index] = value;
        }
        _ => anyhow::bail!("请确认唯一的同名工程预设后再覆盖"),
    }
    Ok(())
}
