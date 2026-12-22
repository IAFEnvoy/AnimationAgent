use super::*;
use std::collections::BTreeMap;

type Key = (&'static str, String);
struct Row {
    key: Key,
    title: String,
    path: String,
    refs: Vec<String>,
    duplicate: Arc<Vec<String>>,
    removable: bool,
}
// Include map keys, plugin fields and plain media paths, not just the known refId fields.
fn locations(v: &V, path: &str, out: &mut BTreeMap<String, Vec<String>>) {
    match v {
        V::Object(m) => {
            for (k, child) in m {
                let next = format!("{path}/{}", k.replace('~', "~0").replace('/', "~1"));
                if let Some(paths) = out.get_mut(k) {
                    paths.push(next.clone());
                }
                locations(child, &next, out);
            }
        }
        V::Array(a) => {
            for (i, child) in a.iter().enumerate() {
                locations(child, &format!("{path}/{i}"), out);
            }
        }
        V::String(s) => {
            if let Some(paths) = out.get_mut(s) {
                paths.push(path.into());
            }
        }
        _ => {}
    }
}
fn analyze(p: &V, index: &crate::package::Index) -> Vec<Row> {
    let mut rows = vec![];
    let mut hits = BTreeMap::new();
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut owners = vec![];
    let mut declarations = BTreeSet::new();
    for (field, label, _) in FIELDS {
        for (i, item) in entries(p, field).into_iter().enumerate() {
            let id = st(item, "id");
            let path = ["url", "audioPath", "path"]
                .into_iter()
                .map(|k| st(item, k))
                .find(|s| !s.is_empty())
                .unwrap_or_default();
            for key in [id, path].into_iter().filter(|s| !s.is_empty()) {
                hits.entry(key.to_owned()).or_insert_with(Vec::new);
            }
            if !path.is_empty() {
                let group = index
                    .get(path)
                    .and_then(|v| v["sha256"].as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| format!("hash:{s}"))
                    .unwrap_or_else(|| format!("path:{path}"));
                groups.entry(group).or_default().push(rows.len());
            }
            let owner = match field {
                "expressions" => {
                    format!("/expressions/{}", id.replace('~', "~0").replace('/', "~1"))
                }
                "compositeCharacters" | "sceneTemplates" => format!("/{field}/{i}"),
                _ => format!("/assets/{field}/{i}"),
            };
            if !path.is_empty() {
                for k in ["url", "audioPath", "path"] {
                    if st(item, k) == path {
                        declarations.insert(format!("{owner}/{k}"));
                    }
                }
            }
            owners.push(owner);
            rows.push(Row {
                key: (field, id.into()),
                title: format!("{label} · {} ({id})", st(item, "name")),
                path: path.into(),
                refs: vec![],
                duplicate: Arc::default(),
                removable: !id.is_empty()
                    && matches!(field, "props" | "backgrounds" | "sounds" | "musics"),
            });
        }
    }
    locations(p, "", &mut hits);
    for (row, owner) in rows.iter_mut().zip(owners) {
        let mut refs = BTreeSet::new();
        for key in [&row.key.1, &row.path] {
            for loc in hits.get(key).into_iter().flatten() {
                if key != &row.key.1 && declarations.contains(loc) {
                    continue;
                }
                if loc != &owner && !loc.starts_with(&format!("{owner}/")) {
                    refs.insert(loc.clone());
                }
            }
        }
        row.refs = refs.into_iter().collect();
        row.removable &= row.refs.is_empty();
    }
    for group in groups.values().filter(|g| g.len() > 1) {
        let names: Arc<Vec<String>> =
            Arc::new(group.iter().map(|&j| rows[j].title.clone()).collect());
        for &i in group {
            rows[i].duplicate = names.clone();
        }
    }
    rows
}
fn clean(p: &mut V, selected: &BTreeSet<Key>) -> Result<()> {
    let allowed: BTreeSet<_> = analyze(p, &Default::default())
        .into_iter()
        .filter(|r| r.removable)
        .map(|r| r.key)
        .collect();
    ensure!(
        !selected.is_empty() && selected.is_subset(&allowed),
        "工程已变化或存在引用，请重新检查"
    );
    let mut next = p.clone();
    for (field, id) in selected {
        crate::library::remove(&mut next, field, id)?;
    }
    *p = next;
    Ok(())
}
#[derive(Clone, Default)]
struct State {
    report: Option<Arc<(V, Vec<Row>)>>,
    selected: BTreeSet<Key>,
    filter: u8,
    message: String,
}
impl State {
    fn refresh(&mut self, doc: &Document) {
        self.selected.clear();
        self.message.clear();
        let index = if crate::package::native(&doc.path) {
            crate::package::index(&doc.path).unwrap_or_else(|e| {
                self.message = format!("清单不可用，仅按路径检查：{e}");
                Default::default()
            })
        } else {
            Default::default()
        };
        self.report = Some(Arc::new((doc.p.clone(), analyze(&doc.p, &index))));
    }
}
pub(super) fn controls(ui: &mut Ui, scope: e::Id, doc: &mut Document, status: &mut String) {
    let id = scope.with("inventory");
    let mut state = ui
        .data_mut(|d| d.remove_temp::<State>(id))
        .unwrap_or_default();
    if ui.button("工程资源 · 引用与整理…").clicked() {
        state.refresh(doc);
    }
    let Some(report) = state.report.clone() else {
        return;
    };
    let mut open = true;
    let enabled = ui.is_enabled();
    e::Window::new("工程资源管理")
        .id(id)
        .open(&mut open)
        .default_width(560.)
        .show(ui.ctx(), |ui| {
            if !enabled {
                ui.disable();
            }
            inventory_ui(ui, doc, status, &mut state, &report)
        });
    if open {
        ui.data_mut(|d| d.insert_temp(id, state));
    }
}
fn inventory_ui(
    ui: &mut Ui,
    doc: &mut Document,
    status: &mut String,
    state: &mut State,
    report: &(V, Vec<Row>),
) {
    let rows = &report.1;
    ui.weak("重复按主文件路径或上次保存的 SHA-256 判断，不代表帧序列相同。引用按 ID 或主路径精确匹配。只整理无引用的道具、背景和音频条目，不删除文件。");
    if ui.button("重新检查").clicked() {
        state.refresh(doc);
        return;
    }
    if report.0 != doc.p {
        ui.colored_label(C::YELLOW, "工程已变化，请重新检查");
        return;
    }
    if !state.message.is_empty() {
        ui.label(&state.message);
    }
    ui.horizontal_wrapped(|ui| {
        for (i, label, count) in [
            (0, "全部", rows.len()),
            (
                1,
                "疑似未用",
                rows.iter().filter(|r| r.refs.is_empty()).count(),
            ),
            (
                2,
                "重复",
                rows.iter().filter(|r| !r.duplicate.is_empty()).count(),
            ),
            (
                3,
                "有引用",
                rows.iter().filter(|r| !r.refs.is_empty()).count(),
            ),
        ] {
            if ui
                .selectable_value(&mut state.filter, i, format!("{label} {count}"))
                .changed()
            {
                state.selected.clear();
            }
        }
    });
    let count = state.selected.len();
    if ui
        .add_enabled(
            count > 0,
            e::Button::new(format!("移除所选未用条目 ({count})…")),
        )
        .clicked()
        && confirm_remove(count)
    {
        match clean(&mut doc.p, &state.selected) {
            Ok(()) => {
                *status = format!("已移除 {count} 项，磁盘文件未改动");
                state.refresh(doc);
            }
            Err(e) => state.message = format!("整理失败：{e:#}"),
        }
        return;
    }
    e::ScrollArea::vertical().max_height(400.).show(ui, |ui| {
        for (i, row) in rows.iter().enumerate() {
            if !match state.filter {
                1 => row.refs.is_empty(),
                2 => !row.duplicate.is_empty(),
                3 => !row.refs.is_empty(),
                _ => true,
            } {
                continue;
            }
            ui.push_id(i, |ui| {
                ui.horizontal(|ui| {
                    let mut chosen = state.selected.contains(&row.key);
                    if ui
                        .add_enabled(row.removable, e::Checkbox::without_text(&mut chosen))
                        .changed()
                    {
                        if chosen {
                            state.selected.insert(row.key.clone());
                        } else {
                            state.selected.remove(&row.key);
                        }
                    }
                    ui.collapsing(
                        format!(
                            "{} · 引用 {} · 重复 {}",
                            row.title,
                            row.refs.len(),
                            row.duplicate.len().saturating_sub(1)
                        ),
                        |ui| {
                            ui.label(&row.path);
                            for name in row.duplicate.iter() {
                                ui.label(format!("同组：{name}"));
                            }
                            for path in &row.refs {
                                ui.monospace(path);
                            }
                            if ui.small_button("复制引用位置").clicked() {
                                ui.ctx().copy_text(row.refs.join("\n"));
                            }
                        },
                    );
                });
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hashes_and_direct_and_nested_references() {
        let p = json!({"assets":{"props":[{"id":"a","url":"x"},{"id":"b","url":"y"}]},"plugin":{"a":true},"episodes":[{"image":"y"}]});
        let mut index = crate::package::Index::new();
        for key in ["x", "y"] {
            index.insert(key.into(), json!({"sha256":"same"}));
        }
        let rows = analyze(&p, &index);
        assert_eq!(rows[0].refs, ["/plugin/a"]);
        assert_eq!(rows[1].refs, ["/episodes/0/image"]);
        assert!(rows.iter().all(|r| !r.removable && r.duplicate.len() == 2));
    }
    #[test]
    fn shared_file_declarations_are_not_scene_references() {
        let p = json!({"assets":{"props":[{"id":"a","url":"x"},{"id":"b","url":"x"}]},"scene":{"refId":"a"}});
        let rows = analyze(&p, &Default::default());
        assert!(!rows[0].removable);
        assert!(rows[1].removable);
        assert_eq!(rows[1].duplicate.len(), 2);
    }
    #[test]
    fn stale_selection_is_atomic_and_duplicate_ids_are_protected() {
        let mut p = json!({"assets":{"props":[{"id":"a"},{"id":"b"},{"id":"c"},{"id":"c"}]},"scene":{"refId":"b"}});
        let before = p.clone();
        let keys = BTreeSet::from([("props", "a".into()), ("props", "b".into())]);
        assert!(clean(&mut p, &keys).is_err());
        assert_eq!(p, before);
        assert!(clean(&mut p, &BTreeSet::from([("props", "c".into())])).is_err());
        clean(&mut p, &BTreeSet::from([("props", "a".into())])).unwrap();
        assert_eq!(entries(&p, "props").len(), 3);
    }
}
