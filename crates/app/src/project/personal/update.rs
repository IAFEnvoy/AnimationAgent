//! Library identity is attached to project definitions, not to detached stage layers.
use super::*;
use crate::project::{document::project_hash, editor::scenes};
const ORIGIN: &str = "aaLibrarySource";
fn baseline(item: &V) -> String {
    let mut copy = item.clone();
    if let Some(m) = copy.as_object_mut() {
        m.remove(ORIGIN);
    }
    project_hash(&copy)
}
pub(super) fn mark(item: &mut V, source: &V, batch: &str, key: &str, root: bool) {
    if source["id"].is_string() {
        item[ORIGIN] = json!({"id":source["id"],"version":source["version"],"group":batch,"key":key,"root":root,"baseline":baseline(item)});
    }
}
#[derive(Clone, Debug)]
pub struct Target {
    pub group: String,
    pub summary: String,
    pub conflicts: usize,
    pub hash: String,
    pub can_merge: bool,
    pub merge_layers: bool,
    manifest_hash: String,
}
fn entries(p: &V) -> Vec<(&str, &V)> {
    let mut all = Vec::new();
    for &field in &snapshot::FIELDS {
        if field == "expressions" {
            if let Some(o) = p[field].as_object() {
                all.extend(o.values().map(|v| (field, v)));
            }
        } else {
            let owner = if snapshot::FIELDS[..4].contains(&field) {
                &p["assets"]
            } else {
                p
            };
            all.extend(arr(owner, field).iter().map(|v| (field, v)));
        }
    }
    all
}
pub fn targets(p: &V, m: &V) -> Vec<Target> {
    let all = entries(p);
    let mut result = vec![];
    let hash = std::cell::OnceCell::new();
    for &(field, item) in &all {
        let src = &item[ORIGIN];
        if src["root"] != true
            || src["id"] != m["source"]["id"]
            || field != m["kind"]
            || src["version"] == m["source"]["version"]
        {
            continue;
        }
        let group = st(src, "group");
        if group.is_empty() {
            continue;
        }
        let mut ids = BTreeSet::new();
        let mut changed = vec![];
        for &(_, v) in &all {
            let o = &v[ORIGIN];
            if o["group"] == group && o["id"] == src["id"] {
                ids.insert(st(v, "id"));
                if o["baseline"] != baseline(v) {
                    changed.push(st(v, "name"));
                }
            }
        }
        let mut affected = vec![];
        for scene in scenes(p) {
            let mut found = false;
            let _ = snapshot::refs(&mut scene.clone(), &mut |_, s| {
                found |= ids.contains(s.as_str());
                Ok(())
            });
            if found {
                affected.push(st(scene, "title"));
            }
        }
        let mut summary = format!(
            "{} · v{} → v{} · {} 个定义 · {} 个引用场景",
            st(item, "name"),
            src["version"],
            m["source"]["version"],
            ids.len(),
            affected.len()
        );
        if !affected.is_empty() {
            summary.push_str(&format!("\n{}", affected.join("、")))
        }
        if !changed.is_empty() {
            summary.push_str(&format!(
                "\n本地改动 {} 项：{}",
                changed.len(),
                changed.join("、")
            ))
        }
        let delta = layers::diff(p, m, group);
        summary.push_str(&delta.summary());
        result.push(Target {
            can_merge: delta.available(),
            merge_layers: false,
            manifest_hash: project_hash(m),
            group: group.to_owned(),
            summary,
            conflicts: changed.len(),
            hash: hash.get_or_init(|| project_hash(p)).clone(),
        });
    }
    result
}
// Keep the root's local ID even when the user chose a different source definition for v2.
// Dependencies match by source key and kind only. Retired definitions are retained for old scenes.
pub(super) fn bindings(p: &V, m: &V, group: &str) -> Result<BTreeMap<String, String>> {
    let mut ids = BTreeMap::new();
    let mut roots = 0;
    for (kind, item) in entries(p) {
        let src = &item[ORIGIN];
        if src["group"] != group || src["id"] != m["source"]["id"] {
            continue;
        }
        let key = if src["root"] == true {
            roots += 1;
            ensure!(kind == m["kind"], "素材类别已改变");
            st(m, "key")
        } else {
            st(src, "key")
        };
        if arr(&m["data"], "entries")
            .iter()
            .any(|e| e["kind"] == kind && e["item"]["id"] == key)
        {
            ensure!(
                ids.insert(key.to_owned(), st(item, "id").to_owned())
                    .is_none(),
                "重复的来源标识，请改用独立导入"
            );
        }
    }
    ensure!(roots == 1, "来源不明确，未替换");
    Ok(ids)
}
impl Store {
    pub fn update(
        &self,
        mut m: V,
        base: &Path,
        p: &mut V,
        target: &Target,
        overwrite: bool,
    ) -> Result<V> {
        ensure!(target.hash == project_hash(p), "预览后工程已变更");
        let actual = targets(p, &m)
            .into_iter()
            .find(|t| t.group == target.group)
            .context("找不到来源版本")?;
        ensure!(
            actual.conflicts == 0 || overwrite,
            "存在本地修改，请明确确认替换"
        );
        ensure!(
            target.manifest_hash == actual.manifest_hash,
            "更新版本与预览不一致"
        );
        let delta = target
            .merge_layers
            .then(|| layers::diff(p, &m, &target.group));
        m["replaceGroup"] = json!(target.group);
        let root = self.import(m, base, p)?;
        if let Some(delta) = delta {
            delta.apply(p);
        }
        Ok(root)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn update_only_selected_instance() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let base = dir.path();
        let mut db = Store::open(&base.join("library"))?;
        let mut p = json!({"assets":{"props":[{"id":"p","name":"旧"}]},"episodes":[{"scenes":[{"title":"第一场"}]}]});
        let id = db.publish(db.prepare(capture(&p, "props", "p")?, base)?, None)?;
        let old = db.get(&id, 1)?;
        let a = db.import(old.clone(), base, &mut p)?;
        db.import(old, base, &mut p)?;
        p["assets"]["props"][0]["name"] = json!("新版");
        db.publish(
            db.prepare(capture(&p, "props", "p")?, base)?,
            Some((&id, 1)),
        )?;
        let m = db.get(&id, 2)?;
        p["episodes"][0]["scenes"][0]["setup"] = json!({"objects":[{"refId":a["id"]}]});
        let stale = targets(&p, &m);
        assert_eq!(stale.len(), 2);
        assert!(stale[0].summary.contains("第一场"));
        p["assets"]["props"][1]["name"] = json!("本地");
        assert!(db.update(m.clone(), base, &mut p, &stale[0], true).is_err());
        let list = targets(&p, &m);
        assert_eq!(list[0].conflicts, 1);
        assert!(db.update(m.clone(), base, &mut p, &list[0], false).is_err());
        db.update(m, base, &mut p, &list[0], true)?;
        assert_eq!(p["assets"]["props"][1]["id"], a["id"]);
        assert_eq!(p["assets"]["props"][1]["name"], "新版");
        assert_eq!(p["assets"]["props"][2]["name"], "旧");
        Ok(())
    }
}
