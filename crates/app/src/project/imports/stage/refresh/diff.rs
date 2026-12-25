use super::*;

mod rebind;

struct Leaf {
    symbol: String,
    owner: String,
    owner_index: usize,
    item: String,
    identity: String,
    verified: bool,
    source: String,
    path: String,
    label: String,
    index: usize,
}
// Generated IDs distinguish instances within a scene, never across imports.
fn index(scene: &V) -> Vec<Leaf> {
    let objects = arr(&scene["setup"], "objects");
    let ids: HashMap<_, _> = objects
        .iter()
        .enumerate()
        .filter(|(_, o)| !st(o, "id").is_empty())
        .map(|(i, o)| (st(o, "id"), i))
        .collect();
    let mut leaves = vec![];
    for (index, o) in objects
        .iter()
        .enumerate()
        .filter(|(_, o)| artwork(o) || o["aaArtworkBase"].is_string())
    {
        let mut owner_index = index;
        let mut p = o;
        let mut path = vec![];
        let mut names = vec![];
        for _ in 0..64 {
            if let Some(symbol) = p["aaSymbol"].as_str() {
                let item = st(p, "aaXflItem");
                let source = st(p, "aaXflSource");
                let identity =
                    json!([source, item, if item.is_empty() { symbol } else { "" }]).to_string();
                names.reverse();
                leaves.push(Leaf {
                    symbol: symbol.into(),
                    owner: st(p, "id").into(),
                    owner_index,
                    item: item.into(),
                    identity,
                    verified: !source.is_empty() || !item.is_empty(),
                    source: source.into(),
                    path: json!(path).to_string(),
                    label: names.join(" / "),
                    index,
                });
                break;
            }
            names.push(st(p, "name"));
            path.push(json!([p["type"], p["name"], p["aaXflLayer"]]));
            let Some(&parent) = ids.get(st(p, "parentId")) else {
                break;
            };
            owner_index = parent;
            p = &objects[parent];
        }
    }
    leaves
}
#[derive(Default)]
pub(super) struct Plan {
    pub(super) rows: Vec<(String, Option<bool>)>,
    edits: Vec<Edit>,
    rebindings: Vec<rebind::Rebind>,
}
struct Edit {
    row: usize,
    target: [usize; 3],
    source: [usize; 2],
}
impl Plan {
    fn note(&mut self, text: String) {
        self.rows.push((text, None));
    }
    pub(super) fn apply(&self, project: &mut V, sources: &[V], choices: &[bool]) -> usize {
        let mut changed = 0;
        for edit in &self.edits {
            if !choices.get(edit.row).copied().unwrap_or(false) {
                continue;
            }
            let [e, s, i] = edit.target;
            let [t, j] = edit.source;
            let old = &mut project["episodes"][e]["scenes"][s]["setup"]["objects"][i];
            let new = &sources[t]["setup"]["objects"][j];
            for k in ART {
                if let Some(v) = new.get(*k) {
                    old[*k] = v.clone()
                } else {
                    old.as_object_mut().unwrap().remove(*k);
                }
            }
            old["aaArtworkBase"] = new["aaArtworkBase"].clone();
            changed += 1;
        }
        changed
    }

    pub(super) fn apply_rebindings(&self, project: &mut V, choices: &[bool]) -> usize {
        self.rebindings
            .iter()
            .filter(|binding| binding.apply(project, choices))
            .count()
    }
}
pub(super) fn plan(project: &V, sources: &[V], episode: Option<usize>) -> Plan {
    let mut result = Plan::default();
    let mut map = BTreeMap::new();
    let mut symbols = HashMap::new();
    let mut names = BTreeSet::new();
    let mut source_files = BTreeSet::new();
    let mut origins = BTreeMap::<String, BTreeSet<String>>::new();
    let mut bindings = rebind::Candidates::default();
    for (t, s) in sources.iter().enumerate() {
        let mut seen = BTreeSet::new();
        let leaves = index(s);
        bindings.add(s, &leaves);
        for leaf in leaves {
            names.insert(leaf.symbol.clone());
            origins
                .entry(leaf.symbol.clone())
                .or_default()
                .insert(leaf.source.clone());
            if !leaf.source.is_empty() {
                source_files.insert(leaf.source.clone());
            }
            let name = symbols
                .entry(leaf.identity.clone())
                .or_insert(Some(leaf.symbol.clone()));
            if name.as_ref() != Some(&leaf.symbol) {
                *name = None;
            }
            let key = (leaf.identity, leaf.path);
            let unique = seen.insert((key.clone(), leaf.owner));
            let value = map
                .entry(key)
                .or_insert((Some([t, leaf.index]), leaf.label));
            if !unique
                || value.0.is_some_and(|[a, b]| {
                    sources[a]["setup"]["objects"][b]["aaArtworkBase"]
                        != s["setup"]["objects"][leaf.index]["aaArtworkBase"]
                })
            {
                value.0 = None;
            }
        }
    }
    // A unique unchanged baseline is a hint for a moved/renamed part, never an edit key.
    let mut hints = HashMap::new();
    for ((identity, _), (candidate, label)) in &map {
        if let Some([t, j]) = *candidate {
            let base = st(&sources[t]["setup"]["objects"][j], "aaArtworkBase");
            hints
                .entry((identity.as_str(), base))
                .and_modify(|hint| *hint = None)
                .or_insert(Some(label.clone()));
        }
    }
    let mut matched = BTreeSet::new();
    let mut notices = BTreeSet::new();
    for (e, ep) in arr(project, "episodes").iter().enumerate() {
        if episode.is_some_and(|v| v != e) {
            continue;
        }
        for (s, scene) in arr(ep, "scenes").iter().enumerate() {
            let leaves = index(scene);
            let offered = bindings.offer(
                &mut result,
                &mut matched,
                &source_files,
                scene,
                &leaves,
                [e, s],
            );
            let mut seen = BTreeSet::new();
            let mut duplicates = BTreeSet::new();
            for l in &leaves {
                let key = (&l.owner, &l.path);
                if !seen.insert(key) {
                    duplicates.insert(key);
                }
            }
            for l in &leaves {
                if offered.contains(&l.owner_index) {
                    continue;
                }
                let label = format!(
                    "第{}集 / {} / {} / {}",
                    e + 1,
                    st(scene, "name"),
                    l.symbol,
                    l.label
                );
                if !l.verified || !symbols.contains_key(&l.identity) {
                    if source_files.contains(&l.source) && !names.contains(&l.symbol) {
                        notices
                            .insert(format!("所选源场景未包含元件（可能已删除或改名）：{label}"));
                    } else if names.contains(&l.symbol) {
                        let reason = if origins.get(&l.symbol).is_some_and(|o| o.len() > 1) {
                            "同名元件来自多个源文件，请分别重导"
                        } else if !l.source.is_empty() && !source_files.contains(&l.source) {
                            "源文件可能已移动，或存在跨源同名元件"
                        } else {
                            "元件标识不一致"
                        };
                        notices.insert(format!("来源不明或不符，跳过：{label}（{reason}）"));
                    }
                    continue;
                }
                let Some(name) = &symbols[&l.identity] else {
                    notices.insert(format!("元件标识重复：{label}"));
                    continue;
                };
                if name != &l.symbol {
                    notices.insert(format!("元件重命名（保留本地名称）：{} → {name}", l.symbol));
                }
                let key = (l.identity.clone(), l.path.clone());
                let Some((candidate, _)) = map.get(&key) else {
                    let base = st(&scene["setup"]["objects"][l.index], "aaArtworkBase");
                    if let Some(Some(target)) = hints.get(&(l.identity.as_str(), base)) {
                        result.note(format!("疑似重命名或移动：{label} → {target}"));
                    } else {
                        result.note(format!("源中缺失或层级变化：{label}"));
                    }
                    continue;
                };
                matched.insert(key);
                let Some(source) = *candidate else {
                    result.note(format!("源路径重复或外观不一致：{label}"));
                    continue;
                };
                if duplicates.contains(&(&l.owner, &l.path)) {
                    result.note(format!("本地路径重复：{label}"));
                    continue;
                }
                let old = &scene["setup"]["objects"][l.index];
                let new = &sources[source[0]]["setup"]["objects"][source[1]];
                let current = digest(old);
                if current == new["aaArtworkBase"] {
                    continue;
                }
                let safe = !l.source.is_empty() && old["aaArtworkBase"] == current;
                let action = if l.source.is_empty() {
                    "仅元件 ID 匹配，未验证文件，覆盖本地"
                } else if safe {
                    "更新"
                } else if old["aaArtworkBase"] == new["aaArtworkBase"] {
                    "仅本地修改，恢复源版"
                } else {
                    "冲突或无基线，覆盖本地"
                };
                result.edits.push(Edit {
                    row: result.rows.len(),
                    target: [e, s, l.index],
                    source,
                });
                let fields = ART
                    .iter()
                    .copied()
                    .filter(|key| old[*key] != new[*key])
                    .collect::<Vec<_>>()
                    .join(", ");
                result.rows.push((
                    format!("{action}：{label} [{}]（{fields}）", st(old, "id")),
                    Some(safe),
                ));
            }
        }
    }
    for (key, (_, label)) in map {
        if !matched.contains(&key) {
            if let Some(name) = &symbols[&key.0] {
                notices.insert(format!("源新增或未匹配：{name} / {label}"));
            }
        }
    }
    for text in notices {
        result.note(text)
    }
    result
}
