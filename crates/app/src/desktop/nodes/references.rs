use super::*;
impl Draft {
    fn import_defs(&mut self, fx: &Plugin, objects: &[V], text: &str) -> Result<()> {
        let data = crate::project::xml::decode(text)?;
        ensure!(
            data["format"] == "aa-defs-1" && data["family"] == fx.graph_family(),
            "引用库格式或着色器及贴图不匹配"
        );
        let mut next = self.clone();
        for (key, def) in data["defs"].as_object().context("缺少定义")? {
            next.defs[key] = def.clone();
        }
        let mut doc = next.snapshot(objects);
        fx.graph.plan(&doc)?;
        for (key, def) in data["defs"].as_object().unwrap() {
            let count = def["ports"].as_u64().context("端口无效")?;
            ensure!((1..=4).contains(&count), "端口无效");
            doc["root"] =
                json!([{"id":"aa_instance","ref":key,"inputs":vec!["source";count as usize]}]);
            fx.graph.plan(&doc)?;
        }
        self.defs = doc["defs"].clone();
        Ok(())
    }
    fn definitions(&self, fx: &Plugin, objects: &[V]) -> Result<String> {
        let doc = self.snapshot(objects);
        fx.graph.plan(&doc)?;
        ensure!(doc["defs"].is_object(), "请先创建引用");
        let text = crate::project::xml::encode(
            &json!({"format":"aa-defs-1","family":fx.graph_family(),"defs":doc["defs"]}),
        );
        ensure!(text.len() <= 1048576, "引用库超过 1 MiB");
        Ok(text)
    }

    pub(super) fn snapshot(&self, objects: &[V]) -> V {
        let mut rows = &self.rows;
        let mut defs = self.defs.clone();
        for (p, i) in self.parents.iter().rev() {
            defs[st(&p[*i], "ref")]["rows"] = json!(rows);
            rows = p;
        }
        let mut v = if defs == json!({}) {
            json!(rows)
        } else {
            json!({"format":"aa-links-1","root":rows,"defs":defs})
        };
        links::visit(&mut v, |row| {
            links::bind(row, objects);
        });
        v
    }
    pub(super) fn flat(&self, fx: &Plugin, objects: &[V]) -> Result<(V, Option<usize>)> {
        let mut path = self.parents.iter().map(|(_, i)| *i).collect::<Vec<_>>();
        path.push(self.selected);
        let (mut rows, pass) = links::compile(&self.snapshot(objects), &fx.graph.resources, &path)?;
        // Object inputs may enter through instance ports. Attach their hints to the emitted pass too.
        links::visit(&mut rows, |r| {
            links::bind(r, objects);
        });
        Ok((rows, pass))
    }
    pub(super) fn extract(&mut self) -> Result<()> {
        let set = self.members();
        let a = *set.first().unwrap();
        let b = *set.last().unwrap();
        ensure!(b - a + 1 == set.len(), "请选择连续的节点");
        let name = self.tools.label.trim();
        ensure!(!name.is_empty(), "请输入子图名");
        let mut body = self.rows[a..=b].to_vec();
        ensure!(
            !self.rows[b + 1..]
                .iter()
                .flat_map(|r| arr(r, "inputs"))
                .any(|x| self.rows[a..b].iter().any(|r| r["id"] == *x)),
            "子图只能通过末节点向外输出"
        );
        let mut ports = Vec::<V>::new();
        for row in &mut body {
            row.as_object_mut().unwrap().remove("top");
            row.as_object_mut().unwrap().remove("left");
            for x in row["inputs"].as_array_mut().unwrap() {
                if *x == "source"
                    || x.as_str().is_some_and(|s| s.starts_with('$'))
                    || self.rows[..a].iter().any(|r| r["id"] == *x)
                {
                    let k = ports.iter().position(|v| v == x).unwrap_or_else(|| {
                        ports.push(x.clone());
                        ports.len() - 1
                    });
                    *x = json!(format!("${}", k));
                }
            }
        }
        if ports.is_empty() {
            ports.push(json!("source"));
        }
        ensure!(ports.len() <= 4, "最多 4 个外部端口");
        let key = uid();
        self.defs[&key] = json!({"rows":body,"ports":ports.len(),"name":name});
        let row = json!({"id":self.rows[b]["id"],"ref":key,"inputs":ports});
        self.rows.splice(a..=b, [row]);
        self.selected = a;
        Ok(())
    }
    pub(super) fn navigate(&mut self, enter: bool) -> Result<()> {
        if enter {
            let key = st(&self.rows[self.selected], "ref");
            ensure!(
                self.parents.len() < links::DEPTH
                    && !self.parents.iter().any(|(p, i)| p[*i]["ref"] == key),
                "循环引用或嵌套过深"
            );
            let rows = arr(&self.defs[key], "rows");
            ensure!(
                (1..=links::MAX).contains(&rows.len())
                    && rows
                        .iter()
                        .all(|r| (1..=4).contains(&arr(r, "inputs").len())),
                "子图结构无效"
            );
            self.parents.push((
                std::mem::replace(&mut self.rows, rows.to_vec()),
                self.selected,
            ));
            self.selected = 0;
        } else if let Some((rows, i)) = self.parents.pop() {
            let key = st(&rows[i], "ref").to_owned();
            self.defs[key]["rows"] = V::Array(std::mem::replace(&mut self.rows, rows));
            self.selected = i;
        }
        Ok(())
    }
    fn each_row(&mut self, mut f: impl FnMut(&mut V)) {
        self.rows.iter_mut().for_each(&mut f);
        for def in self.defs.as_object_mut().unwrap().values_mut() {
            if let Some(rows) = def.get_mut("rows").and_then(V::as_array_mut) {
                rows.iter_mut().for_each(&mut f);
            }
        }
    }
    pub(super) fn references(&mut self, ui: &mut Ui, fx: &Plugin, objects: &[V]) {
        if self.parents.is_empty() {
            let mut targets = std::collections::BTreeMap::new();
            self.each_row(|r| {
                links::bind(r, objects);
                for (k, input) in arr(r, "inputs").iter().enumerate() {
                    if let Some(("@object" | "@post", id)) =
                        input.as_str().and_then(|s| s.split_once(':'))
                    {
                        targets.insert(
                            id.to_owned(),
                            st(&r["bindings"][k.to_string()], "name").to_owned(),
                        );
                    }
                }
            });
            if !targets.is_empty() {
                let missing = targets
                    .keys()
                    .filter(|id| !objects.iter().any(|o| o["id"] == **id))
                    .count();
                if missing > 0 {
                    ui.colored_label(GOLD, format!("{missing} 个对象缺失或重名，请重新绑定"));
                }
                ui.collapsing("场景对象绑定 · 同步修改整张图", |ui| {
                    for (id, name) in targets {
                        e::ComboBox::from_id_salt(("rebind", &id))
                            .selected_text(format!("{name} ({id})"))
                            .show_ui(ui, |ui| {
                                for obj in objects {
                                    let new = st(obj, "id");
                                    if new.is_empty()
                                        || matches!(
                                            st(obj, "type"),
                                            "camera" | "light" | "audio" | "mask"
                                        )
                                    {
                                        continue;
                                    }
                                    if ui
                                        .selectable_label(
                                            new == id,
                                            format!("{} ({new})", st(obj, "name")),
                                        )
                                        .clicked()
                                    {
                                        self.each_row(|r| {
                                            if let Some(inputs) =
                                                r.get_mut("inputs").and_then(V::as_array_mut)
                                            {
                                                for input in inputs {
                                                    if let Some((prefix, old)) = input
                                                        .as_str()
                                                        .and_then(|s| s.split_once(':'))
                                                        && old == id
                                                        && matches!(prefix, "@post" | "@object")
                                                    {
                                                        *input = json!(format!("{prefix}:{new}"));
                                                    }
                                                }
                                            }
                                            links::bind(r, objects);
                                        });
                                    }
                                }
                            });
                    }
                });
            }
        } else {
            for r in &mut self.rows {
                links::bind(r, objects);
            }
        }
        if !fx.graph.editable {
            return;
        }
        let result = ui
            .horizontal_wrapped(|ui| -> Result<()> {
                ui.label("根图");
                for (p, i) in &self.parents {
                    ui.label(format!("› {}", st(&self.defs[st(&p[*i], "ref")], "name")));
                }
                if !self.parents.is_empty() && ui.button("返回上层").clicked() {
                    self.navigate(false)?;
                } else if ui
                    .button("选区转引用")
                    .on_hover_text("使用下方组名，连续选区的末节点为输出")
                    .clicked()
                {
                    self.extract()?;
                } else if self.rows[self.selected].get("ref").is_some()
                    && ui.button("编辑共享定义").clicked()
                {
                    self.navigate(true)?;
                } else {
                    if self.parents.is_empty() {
                        if ui.button("保存引用库").clicked()
                            && let Some(path) = library::dialog()
                                .set_file_name("definitions.xml")
                                .save_file()
                        {
                            use std::io::Write;
                            let mut tmp = tempfile::NamedTempFile::new_in(
                                path.parent().context("无效目录")?,
                            )?;
                            tmp.write_all(self.definitions(fx, objects)?.as_bytes())?;
                            tmp.persist_noclobber(path).context("请使用新的文件名")?;
                            self.tools.message = "已保存引用库".into();
                        }
                        if ui.button("导入并更新同 ID 定义").clicked()
                            && let Some(path) = library::dialog().pick_file()
                        {
                            use std::io::Read;
                            let mut text = String::new();
                            std::fs::File::open(path)?
                                .take(1048577)
                                .read_to_string(&mut text)?;
                            ensure!(text.len() <= 1048576, "引用库超过 1 MiB");
                            self.import_defs(fx, objects, &text)?;
                            self.tools.message = "已更新草稿中的共享定义，可追加引用或取消".into();
                        }
                    }
                    let mut insert = None;
                    ui.menu_button("追加引用", |ui| {
                        for (key, def) in self.defs.as_object().unwrap() {
                            if ui
                                .push_id(key, |ui| ui.button(st(def, "name")).on_hover_text(key))
                                .inner
                                .clicked()
                            {
                                insert = Some(key.clone());
                                ui.close();
                            }
                        }
                    });
                    if let Some(key) = insert {
                        let mut next = self.clone();
                        next.add();
                        let row = &mut next.rows[next.selected];
                        row["ref"] = json!(key);
                        row["inputs"] = json!(vec![
                            row["inputs"][0].clone();
                            n(&self.defs[&key], "ports", 1.).clamp(1., 4.)
                                as usize
                        ]);
                        next.flat(fx, objects)?;
                        *self = next;
                    } else {
                        return Ok(());
                    }
                }
                self.tools.marks.clear();
                self.tools.message.clear();
                self.wire = None;
                Ok(())
            })
            .inner;
        if let Err(e) = result {
            self.tools.message = e.to_string();
        }
    }
}

#[test]
fn linked_library_roundtrip() -> Result<()> {
    let catalog = crate::effects::snapshot();
    let fx = catalog
        .plugins
        .values()
        .find(|p| p.id.ends_with(".node_lab"))
        .unwrap();
    let mut d = Draft::new(
        &json!({"nodes":[{"id":"a","op":4,"inputs":["source"]}]}),
        fx,
    );
    d.extract()?;
    d.tools.label = "wrapper".into();
    d.extract()?;
    d.rows
        .push(json!({"id":"b","ref":d.rows[0]["ref"],"inputs":["a"]}));
    let mut old = d.clone();
    d.navigate(true)?;
    d.navigate(true)?;
    d.rows[0]["amount"] = json!(0.25);
    let (flat, pass) = d.flat(fx, &[])?;
    assert_eq!(pass, Some(0));
    assert_eq!(flat[1]["amount"], 0.25);
    d.navigate(false)?;
    d.navigate(false)?;
    old.import_defs(fx, &[], &d.definitions(fx, &[])?)?;
    assert_eq!(old.flat(fx, &[])?.0, flat);
    let mut cycle = d.snapshot(&[]);
    let key = st(&cycle["root"][0], "ref").to_owned();
    cycle["defs"][&key]["rows"][0]["ref"] = json!(key);
    assert!(fx.graph.plan(&cycle).is_err());
    let mut chain = vec![json!({"id":"start","inputs":["source"]})];
    for i in 1..=64 {
        let input = chain.last().unwrap()["id"].clone();
        chain.push(json!({"id":format!("n{i}"),"inputs":[input]}));
    }
    assert!(fx.graph.plan(&json!(chain)).is_err());
    chain.pop();
    assert_eq!(fx.graph.plan(&json!(chain))?.nodes.len(), 64);
    Ok(())
}

#[test]
fn object_hints_roundtrip() -> Result<()> {
    let catalog = crate::effects::snapshot();
    let fx = catalog
        .plugins
        .values()
        .find(|p| p.id.ends_with(".node_lab"))
        .unwrap();
    let mut row = json!({"id":"a","inputs":["@post:old","@object:old"]});
    let mut o = json!({"id":"old","name":"人物 & 树","type":"prop"});
    links::bind(&mut row, &[o.clone()]);
    let dir = tempfile::tempdir()?;
    let draft = Draft::new(&V::Null, fx);
    let path = fx.export_graph(
        dir.path(),
        &draft.tools.identity,
        &fx.params(),
        &json!([row]),
    )?;
    let mut restored = Plugin::read(&path)?.graph.defaults[0].clone();
    o["id"] = json!("new");
    let mut another = o.clone();
    another["id"] = json!("ambiguous");
    assert_eq!(links::bind(&mut restored, &[o.clone(), another]), 2);
    assert_eq!(restored["inputs"][0], "@post:old");
    assert_eq!(links::bind(&mut restored, &[o]), 0);
    assert_eq!(restored["inputs"], json!(["@post:new", "@object:new"]));
    Ok(())
}
