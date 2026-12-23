//! Three-way, field-level updates for already expanded character instances.
//! Stable template/layer IDs only; never infer ownership from display names.
use super::*;
use crate::project::document::project_hash;

#[derive(Default)]
pub(super) struct Delta {
    edits: Vec<(usize, usize, usize, &'static str, Option<V>)>,
    parts: [usize; 3],
    local: usize,
    skipped: usize,
}
impl Delta {
    pub(super) fn summary(&self) -> String {
        if self.parts == [0; 3] && self.edits.is_empty() && self.local == 0 && self.skipped == 0 {
            return String::new();
        }
        format!(
            "\n分件对比：新增 {} · 移除 {} · 修改 {}\n展开图层：可合并 {} 项属性，保留本地 {} 项，跳过不明确或结构变化 {} 项",
            self.parts[0],
            self.parts[1],
            self.parts[2],
            self.edits.len(),
            self.local,
            self.skipped
        )
    }
    pub(super) fn available(&self) -> bool {
        !self.edits.is_empty()
    }
    pub(super) fn apply(self, p: &mut V) {
        for (ep, sc, i, k, value) in self.edits {
            let o = &mut p["episodes"][ep]["scenes"][sc]["setup"]["objects"][i];
            if let Some(v) = value {
                o[k] = v;
            } else if let Some(fields) = o.as_object_mut() {
                fields.remove(k);
            }
        }
    }
}

fn unique<'a>(items: &'a [V], id: &str) -> Option<&'a V> {
    if id.is_empty() {
        return None;
    }
    let mut matches = items.iter().filter(|o| o["id"] == id);
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

pub(super) fn diff(p: &V, m: &V, group: &str) -> Delta {
    let mut delta = Delta::default();
    let Ok(ids) = update::bindings(p, m, group) else {
        return delta;
    };
    let mut templates = BTreeMap::new();
    for entry in arr(&m["data"], "entries")
        .iter()
        .filter(|e| e["kind"] == "compositeCharacters")
    {
        let new = &entry["item"];
        let Some(id) = ids.get(st(new, "id")) else {
            continue;
        };
        let Some(old) = unique(arr(p, "compositeCharacters"), id) else {
            continue;
        };
        let old_parts = arr(old, "objects")
            .iter()
            .map(|v| (st(v, "id"), v))
            .collect::<BTreeMap<_, _>>();
        let new_parts = arr(new, "objects");
        let mut seen = BTreeSet::new();
        for part in new_parts {
            let key = st(part, "id");
            if key.is_empty() || !seen.insert(key) {
                continue;
            }
            if let Some(previous) = old_parts.get(key) {
                let mut mapped = part.clone();
                if let Some(id) = ids.get(st(part, "refId")) {
                    mapped["refId"] = json!(id);
                }
                delta.parts[2] += usize::from(**previous != mapped);
            } else {
                delta.parts[0] += 1;
            }
        }
        delta.parts[1] += old_parts.keys().filter(|k| !seen.contains(**k)).count();
        let mut clean = old.clone();
        let Some(obj) = clean.as_object_mut() else {
            continue;
        };
        obj.remove("aaLibrarySource");
        if old["aaLibrarySource"]["baseline"] != project_hash(&clean)
            || old["rootCompositeId"] != new["rootCompositeId"]
        {
            delta.skipped += 1;
            continue;
        }
        templates.insert(id.as_str(), (old, new));
    }
    if templates.is_empty() {
        return delta;
    }
    for (ep, episode) in arr(p, "episodes").iter().enumerate() {
        for (sc, scene) in arr(episode, "scenes").iter().enumerate() {
            let objects = arr(&scene["setup"], "objects");
            let mut lookup = BTreeMap::new();
            if objects
                .iter()
                .enumerate()
                .any(|(i, o)| lookup.insert(st(o, "id"), i).is_some())
            {
                delta.skipped += 1;
                continue;
            }
            for (i, instance) in objects.iter().enumerate() {
                let key = st(instance, "aaTemplateLayer");
                if key.is_empty() {
                    continue;
                }
                let mut root = instance;
                for _ in 0..64 {
                    if root["extraInfo"]["kind"] == "cast_model" {
                        break;
                    }
                    let Some(&j) = lookup.get(st(root, "parentId")) else {
                        break;
                    };
                    root = &objects[j];
                }
                if root["extraInfo"]["kind"] != "cast_model" {
                    continue;
                }
                let Some(&(old, new)) = templates.get(st(&root["extraInfo"], "characterId")) else {
                    continue;
                };
                if root["aaTemplateLayer"] != old["rootCompositeId"]
                    || key == st(old, "rootCompositeId")
                {
                    continue;
                }
                let (Some(a), Some(b)) = (
                    unique(arr(old, "objects"), key),
                    unique(arr(new, "objects"), key),
                ) else {
                    delta.skipped += 1;
                    continue;
                };
                let parent = lookup.get(st(instance, "parentId")).map(|&j| &objects[j]);
                if a["type"] != b["type"]
                    || a["type"] != instance["type"]
                    || a["parentId"] != b["parentId"]
                    || parent.is_none_or(|o| o["aaTemplateLayer"] != a["parentId"])
                {
                    delta.skipped += 1;
                    continue;
                }
                for field in [
                    "name", "width", "height", "scaleX", "scaleY", "rotation", "alpha", "flipX",
                    "flipY", "visible", "color", "refId",
                ] {
                    let mut value = b.get(field).cloned();
                    if field == "refId"
                        && let Some(v) = value.as_mut()
                        && let Some(id) = v.as_str().filter(|s| !s.is_empty())
                    {
                        let Some(local) = ids.get(id) else {
                            delta.skipped += 1;
                            continue;
                        };
                        *v = json!(local);
                    }
                    if a.get(field) == value.as_ref() || instance.get(field) == value.as_ref() {
                        continue;
                    }
                    if a.get(field) != instance.get(field) {
                        delta.local += 1;
                        continue;
                    }
                    delta.edits.push((ep, sc, i, field, value));
                }
            }
        }
    }
    delta
}
