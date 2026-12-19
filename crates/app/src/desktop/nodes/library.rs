use super::*;
use crate::{effects::Identity, project::xml};
use std::{collections::BTreeMap, fs, path::Path};

#[derive(Clone)]
struct Template {
    name: String,
    rows: Vec<V>,
    ports: BTreeMap<String, String>,
}
impl Template {
    fn capture(fx: &Plugin, name: &str, mut rows: Vec<V>, tail: &str) -> Result<Self> {
        let name = name.trim();
        ensure!(
            fx.graph.editable && !name.is_empty() && name.chars().count() <= 32,
            "子图需要 1–32 字名称和可编辑插件"
        );
        ensure!((1..=links::MAX).contains(&rows.len()), "请选择 1–64 个节点");
        let ids = rows
            .iter()
            .map(|r| st(r, "id").to_owned())
            .collect::<BTreeSet<_>>();
        let mut ports = BTreeMap::new();
        for r in &mut rows {
            ensure!(
                r.get("ref").is_none()
                    && !arr(r, "inputs")
                        .iter()
                        .any(|v| v.as_str().is_some_and(|s| s.starts_with('$'))),
                "嵌套引用请在根图导出完整插件"
            );
            let m = r.as_object_mut().context("子图节点格式无效")?;
            m.retain(|k, _| {
                matches!(
                    k.as_str(),
                    "bindings" | "id" | "inputs" | "op" | "amount" | "scale" | "width" | "height"
                )
            });
            for input in arr(r, "inputs") {
                let key = input.as_str().context("无效输入")?;
                if !ids.contains(key)
                    && !fx.graph.resources.iter().any(|s| s == key)
                    && !key.starts_with('@')
                {
                    ensure!(!key.is_empty() && key.len() <= 48, "子图输入无效");
                    ports.insert(key.to_owned(), tail.to_owned());
                }
            }
        }
        let template = Self {
            name: name.to_owned(),
            rows,
            ports,
        };
        template.expand(fx, &[], true)?;
        Ok(template)
    }
    fn expand(&self, fx: &Plugin, base: &[V], replace: bool) -> Result<Vec<V>> {
        let mut result = if replace { vec![] } else { base.to_vec() };
        ensure!(
            result.len() + self.rows.len() <= links::MAX,
            "展开后超过 64 个节点"
        );
        let mut ids = result
            .iter()
            .map(|r| st(r, "id").to_owned())
            .chain(fx.graph.resources.iter().cloned())
            .collect::<BTreeSet<_>>();
        let mut mapping = BTreeMap::new();
        let group = (1..)
            .map(|n| {
                if n == 1 {
                    self.name.clone()
                } else {
                    format!("{} {n}", self.name)
                }
            })
            .find(|name| !result.iter().any(|r| r["group"] == *name))
            .unwrap();
        for item in &self.rows {
            let old = st(item, "id");
            ensure!(
                !old.is_empty()
                    && old != "source"
                    && !fx.graph.resources.iter().any(|k| k == old)
                    && !mapping.contains_key(old),
                "子图节点名称无效或重复"
            );
            let fresh = (1..)
                .map(|i| format!("stage{i}"))
                .find(|k| ids.insert(k.clone()))
                .unwrap();
            let mut row = item.clone();
            row["id"] = json!(fresh);
            row["group"] = json!(group);
            for v in row["inputs"].as_array_mut().context("无效的子图输入")? {
                let key = v.as_str().context("无效输入")?;
                if let Some(internal) = mapping.get(key) {
                    *v = json!(internal);
                } else if let Some(port) = self.ports.get(key) {
                    *v = if replace {
                        json!("source")
                    } else {
                        json!(port)
                    };
                } else {
                    ensure!(
                        key.starts_with('@') || fx.graph.resources.iter().any(|k| k == key),
                        "子图存在前向引用或循环"
                    );
                }
            }
            mapping.insert(old, fresh);
            result.push(row);
        }
        fx.graph.plan(&json!(result))?;
        Ok(result)
    }
    fn write(&self, fx: &Plugin, path: &Path) -> Result<()> {
        let payload = xml::encode(
            &json!({"format":"aa-subgraph-1","family":fx.graph_family(),"name":self.name,"nodes":self.rows}),
        );
        ensure!(payload.len() <= 65536, "子图超过 64 KiB");
        let mut tmp = tempfile::NamedTempFile::new_in(path.parent().context("路径错误")?)?;
        std::io::Write::write_all(&mut tmp, payload.as_bytes())?;
        tmp.persist_noclobber(path)
            .context("无法保存，请使用新文件名")?;
        Ok(())
    }
    fn read(fx: &Plugin, path: &Path, tail: &str) -> Result<Self> {
        use std::io::Read;
        let mut text = String::new();
        fs::File::open(path)?
            .take(65537)
            .read_to_string(&mut text)?;
        ensure!(text.len() <= 65536, "子图超过 64 KiB");
        let data = xml::decode(&text)?;
        ensure!(
            data["format"] == "aa-subgraph-1" && data["family"] == fx.graph_family(),
            "子图格式或着色器及贴图不匹配"
        );
        Self::capture(fx, st(&data, "name"), arr(&data, "nodes").to_vec(), tail)
    }
}
#[derive(Clone)]
pub(super) struct Tools {
    pub(super) marks: BTreeSet<usize>,
    pub(super) label: String,
    pub(super) identity: Identity,
    template: Option<Template>,
    pub(super) message: String,
}
impl Tools {
    pub(super) fn new(fx: &Plugin) -> Self {
        Self {
            marks: BTreeSet::new(),
            label: "分组 1".into(),
            identity: Identity {
                id: format!("local.{}", uid()),
                name: format!("{} · 自定义", fx.name),
                version: "1.0.0".into(),
            },
            template: None,
            message: String::new(),
        }
    }
}
pub(super) fn dialog() -> rfd::FileDialog {
    let mut d = rfd::FileDialog::new().add_filter("AnimationAgent 子图", &["xml"]);
    if let Ok(root) = crate::effects::user_dir() {
        let dir = root.with_file_name("subgraphs");
        if fs::create_dir_all(&dir).is_ok() {
            d = d.set_directory(dir);
        }
    }
    d
}
impl Draft {
    pub(super) fn members(&self) -> BTreeSet<usize> {
        if !self.tools.marks.is_empty() {
            let mut set = self.tools.marks.clone();
            set.insert(self.selected);
            return set;
        }
        let g = st(&self.rows[self.selected], "group");
        self.rows
            .iter()
            .enumerate()
            .filter(|(i, r)| *i == self.selected || (!g.is_empty() && r["group"] == g))
            .map(|(i, _)| i)
            .collect()
    }
    pub(super) fn toolbar(&mut self, ui: &mut Ui, fx: &Plugin, q: &V, objects: &[V]) {
        if let Err(err) = self.actions(ui, fx, q, objects) {
            self.tools.message = format!("{err:#}");
        }
        if !self.tools.message.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(GOLD, &self.tools.message);
                if ui.small_button("关闭提示").clicked() {
                    self.tools.message.clear();
                }
            });
        }
    }
    fn actions(&mut self, ui: &mut Ui, fx: &Plugin, q: &V, objects: &[V]) -> Result<()> {
        let members = self.members();
        let tail = st(self.rows.last().unwrap(), "id").to_owned();
        ui.horizontal_wrapped(|ui| -> Result<()> {
            ui.label(format!("选中 {} 个", members.len()));
            ui.add(
                e::TextEdit::singleline(&mut self.tools.label)
                    .desired_width(106.)
                    .char_limit(32),
            );
            if ui.button("分组 / 改名").clicked() {
                let label = self.tools.label.trim();
                ensure!(!label.is_empty(), "请输入组名");
                for i in &members {
                    self.rows[*i]["group"] = json!(label);
                }
                self.tools.marks.clear();
            }
            if ui.button("取消分组").clicked() {
                for i in &members {
                    self.rows[*i].as_object_mut().unwrap().remove("group");
                }
                self.tools.marks.clear();
            }
            if fx.graph.editable {
                if ui.button("提取子图").clicked() {
                    self.tools.template = Some(Template::capture(
                        fx,
                        &self.tools.label,
                        members.iter().map(|i| self.rows[*i].clone()).collect(),
                        &tail,
                    )?);
                    self.tools.message.clear();
                }
                if ui.button("载入子图").clicked()
                    && let Some(path) = dialog().pick_file()
                {
                    self.tools.template = Some(Template::read(fx, &path, &tail)?);
                    self.tools.message.clear();
                }
            }
            ui.weak("Ctrl 多选 · 拖动整组 · Alt 单独移动");
            Ok(())
        })
        .inner?;
        let mut hide = false;
        if let Some(t) = &mut self.tools.template {
            ui.horizontal_wrapped(|ui| -> Result<()> {
                ui.strong(format!("{} · {} 节点", t.name, t.rows.len()));
                for (key, v) in &mut t.ports {
                    ui.label(key);
                    e::ComboBox::from_id_salt(("port", key))
                        .selected_text(v.as_str())
                        .show_ui(ui, |ui| {
                            ui.selectable_value(v, "source".into(), "原图");
                            for row in &self.rows {
                                let id = st(row, "id");
                                ui.selectable_value(v, id.to_owned(), id);
                            }
                        });
                }
                let insert = ui.button("追加实例").clicked();
                let replace = ui
                    .button("替换草稿")
                    .on_hover_text("所有外部节点输入将映射到原图")
                    .clicked();
                if insert || replace {
                    self.rows = t.expand(fx, &self.rows, replace)?;
                    self.selected = self.rows.len() - 1;
                    self.tools.marks.clear();
                    self.wire = None;
                    self.tools.message.clear();
                    for port in t.ports.values_mut() {
                        *port = st(&self.rows[self.selected], "id").to_owned();
                    }
                }
                if ui.button("保存子图").clicked()
                    && let Some(path) = dialog().set_file_name("subgraph.xml").save_file()
                {
                    t.write(fx, &path)?;
                    self.tools.message = format!("子图已保存到 {}", path.display());
                }
                hide = ui.small_button("收起子图").clicked();
                Ok(())
            })
            .inner?;
        }
        if hide {
            self.tools.template = None;
        }
        ui.collapsing("导出独立插件", |ui| -> Result<()> {
            let flat = self.flat(fx, objects);
            let identity = &mut self.tools.identity;
            ui.horizontal_wrapped(|ui| {
                ui.label("名称");
                ui.add(e::TextEdit::singleline(&mut identity.name).desired_width(150.));
                ui.label("ID");
                ui.add(e::TextEdit::singleline(&mut identity.id).desired_width(258.));
                ui.label("版本");
                ui.add(e::TextEdit::singleline(&mut identity.version).desired_width(76.));
            });
            if self.rows.iter().flat_map(|v| arr(v, "inputs")).any(|x| {
                x.as_str()
                    .is_some_and(|s| s.starts_with("@post:") || s.starts_with("@object:"))
            }) {
                ui.colored_label(
                    GOLD,
                    "跨工程按 ID、同类型唯一别名或名称匹配。重名时请手动指定。",
                );
            }
            if ui.button("选择位置并导出当前草稿").clicked()
                && let Some(base) = rfd::FileDialog::new().pick_folder()
            {
                let dest = fx.export_graph(&base, identity, q, &flat?.0)?;
                self.tools.message = format!(
                    "已导出 {}，可从「特效插件 → 安装插件目录」加载。",
                    dest.display()
                );
            }
            Ok(())
        })
        .body_returned
        .transpose()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plugin_subgraph_ports_and_instances() -> Result<()> {
        let catalog = crate::effects::snapshot();
        let fx = catalog
            .plugins
            .values()
            .find(|p| p.id.ends_with(".node_lab"))
            .unwrap();
        let rows = vec![
            json!({"id":"a","op":4,"amount":0.5,"inputs":["upstream"]}),
            json!({"id":"b","inputs":["upstream"],"scale":0.5}),
            json!({"id":"merge","op":1,"amount":0.3,"inputs":["a","b"]}),
        ];
        let template = Template::capture(fx, "柔光 & 合成", rows, "stage1")?;
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("sub.xml");
        template.write(fx, &path)?;
        assert!(template.write(fx, &path).is_err());
        let mut t = Template::read(fx, &path, "stage1")?;
        let mut first = t.expand(fx, fx.graph.defaults.as_array().unwrap(), false)?;
        assert_eq!(first[1]["inputs"][0], "stage1");
        assert_eq!(first[2]["inputs"][0], "stage1");
        assert_eq!(first[3]["inputs"], json!(["stage2", "stage3"]));
        t.ports.insert("upstream".into(), "stage4".into());
        let mut second = t.expand(fx, &first, false)?;
        assert_eq!(second[4]["inputs"][0], "stage4");
        assert_ne!(first[1]["group"], second[4]["group"]);
        second[4]["amount"] = json!(0.2);
        assert_eq!(second[1]["amount"], 0.5);
        assert!(t.expand(fx, &second, false).is_err());
        t.ports.insert("upstream".into(), "stage7".into());
        assert_eq!(t.expand(fx, &second, false)?.len(), 10);
        assert_eq!(t.expand(fx, &[], true)?[0]["inputs"][0], "source");
        first.swap(1, 3);
        assert!(Template::capture(fx, "循环", first, "source").is_err());
        Ok(())
    }
}

#[test]
fn plugin_bundled_group_example() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let catalog = crate::effects::snapshot();
    let p = crate::package::read(&root.join("examples/grouped-nodes.aaproj"))?;
    let q = &p["episodes"][0]["scenes"][0]["setup"]["objects"][1]["animations"]["a"]["tracks"][0]["effectParams"];
    let fx = catalog.resolve(q)?;
    let mut draft = Draft::new(q, fx);
    assert_eq!(draft.members(), BTreeSet::from([0, 1]));
    draft.selected = 3;
    assert_eq!(draft.members(), BTreeSet::from([2, 3]));
    let exported = Plugin::read(&root.join("effects/org.animationagent.example.softlight-1.0.0"))?;
    assert_eq!(fx.graph_family(), exported.graph_family());
    let template = Template::read(&exported, &root.join("examples/soft-light.xml"), "echo")?;
    let rows = template.expand(fx, &draft.rows[..2], false)?;
    let original = fx.graph.plan(&q["nodes"])?;
    let reconstructed = fx.graph.plan(&json!(rows))?;
    assert_eq!(original.slots, reconstructed.slots);
    for (old, new) in original.settings.iter().zip(reconstructed.settings) {
        assert_eq!(
            (old.op, old.scale, old.amount),
            (new.op, new.scale, new.amount)
        );
    }
    Ok(())
}
