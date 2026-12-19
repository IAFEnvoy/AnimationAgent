use super::*;
use crate::timeline::arr;
pub const MAX: usize = 64;
pub const DEPTH: usize = 8;

struct Compiler<'a> {
    defs: &'a V,
    resources: &'a [String],
    stack: Vec<String>,
    path: Vec<usize>,
    target: &'a [usize],
    selected: Option<usize>,
    out: Vec<V>,
}
impl Compiler<'_> {
    fn scope(&mut self, rows: &[V], ports: &[String]) -> Result<String> {
        ensure!(!rows.is_empty() && rows.len() <= MAX, "子图节点数应为 1–64");
        let mut names = BTreeMap::<&str, String>::new();
        let mut tail = String::new();
        for (i, row) in rows.iter().enumerate() {
            let id = st(row, "id");
            ensure!(
                !id.is_empty()
                    && id.len() <= 48
                    && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    && id != "source"
                    && !self.resources.iter().any(|r| r == id)
                    && !names.contains_key(id),
                "无效或重复节点 {id}"
            );
            let mut inputs = Vec::new();
            ensure!(
                (1..=4).contains(&arr(row, "inputs").len()),
                "需要 1–4 路输入"
            );
            for input in arr(row, "inputs") {
                let k = input.as_str().context("输入无效")?;
                inputs.push(if let Some(p) = k.strip_prefix('$') {
                    ports
                        .get(p.parse::<usize>()?)
                        .context("子图端口不存在")?
                        .clone()
                } else if k == "source"
                    || k.starts_with('@')
                    || self.resources.iter().any(|r| r == k)
                {
                    k.to_owned()
                } else {
                    names
                        .get(k)
                        .with_context(|| format!("未连接前置节点 {k}"))?
                        .clone()
                });
            }
            self.path.push(i);
            tail = if let Some(key) = row.get("ref") {
                let key = key.as_str().context("引用无效")?;
                ensure!(
                    !self.stack.iter().any(|s| s == key),
                    "子图循环引用 {} → {key}",
                    self.stack.join(" → ")
                );
                ensure!(self.stack.len() < DEPTH, "嵌套最多 8 层");
                let def = self
                    .defs
                    .get(key)
                    .with_context(|| format!("子图不存在 {key}"))?;
                ensure!(def["ports"] == inputs.len(), "子图 {key} 端口数量不符");
                self.stack.push(key.to_owned());
                let result = self.scope(arr(def, "rows"), &inputs)?;
                self.stack.pop();
                result
            } else {
                ensure!(self.out.len() < MAX, "展开后最多 64 个节点");
                let mut node = row.clone();
                let mut name = format!("aa_pass{}", self.out.len());
                while self.resources.contains(&name) {
                    name.push('_');
                }
                node["inputs"] = json!(inputs);
                node["id"] = json!(name);
                self.out.push(node);
                name
            };
            if self.path == self.target {
                self.selected = Some(self.out.len() - 1);
            }
            self.path.pop();
            names.insert(id, tail.clone());
        }
        Ok(tail)
    }
}
pub fn compile(v: &V, resources: &[String], target: &[usize]) -> Result<(V, Option<usize>)> {
    if v.is_array() {
        return Ok((v.clone(), target.first().copied()));
    }
    ensure!(
        v["format"] == "aa-links-1" && v["defs"].as_object().is_some_and(|m| m.len() <= MAX),
        "引用图格式无效或定义超过 64"
    );
    // Check inactive definitions too, without recursively expanding shared branches.
    let defs = v["defs"].as_object().unwrap();
    let mut ready = std::collections::BTreeSet::new();
    for _ in 0..DEPTH {
        let mut layer = vec![];
        for (id, def) in defs {
            if ready.contains(id.as_str()) {
                continue;
            }
            ensure!(
                !id.is_empty()
                    && (1..=MAX).contains(&arr(def, "rows").len())
                    && matches!(def["ports"].as_u64(), Some(1..=4)),
                "子图定义或端口无效"
            );
            if arr(def, "rows")
                .iter()
                .all(|r| r.get("ref").is_none() || ready.contains(st(r, "ref")))
            {
                layer.push(id.as_str());
            }
        }
        ready.extend(layer);
        if ready.len() == defs.len() {
            break;
        }
    }
    ensure!(ready.len() == defs.len(), "子图循环引用、缺失或超过 8 层");
    let mut c = Compiler {
        defs: &v["defs"],
        resources,
        stack: vec![],
        path: vec![],
        target,
        selected: None,
        out: vec![],
    };
    c.scope(arr(v, "root"), &[])?;
    Ok((V::Array(c.out), c.selected))
}

pub fn visit(v: &mut V, mut f: impl FnMut(&mut V)) {
    if let Some(rows) = v.as_array_mut() {
        rows.iter_mut().for_each(f);
        return;
    }
    if let Some(root) = v.get_mut("root").and_then(V::as_array_mut) {
        root.iter_mut().for_each(&mut f);
    }
    if let Some(defs) = v.get_mut("defs").and_then(V::as_object_mut) {
        for def in defs.values_mut() {
            if let Some(rows) = def.get_mut("rows").and_then(V::as_array_mut) {
                rows.iter_mut().for_each(&mut f);
            }
        }
    }
}
pub fn bind(row: &mut V, objects: &[V]) -> usize {
    let mut missing = 0;
    let mut hints = json!({});
    for i in 0..arr(row, "inputs").len() {
        let Some((prefix, id)) = row["inputs"][i].as_str().and_then(|s| s.split_once(':')) else {
            continue;
        };
        if !matches!(prefix, "@object" | "@post") {
            continue;
        }
        let key = i.to_string();
        let h = &row["bindings"][&key];
        let unique = |field: &str| {
            let mut candidates = objects.iter().filter(|o| {
                h["id"] == id
                    && !st(h, field).is_empty()
                    && o[field] == h[field]
                    && o["type"] == h["type"]
            });
            let first = candidates.next()?;
            candidates.next().is_none().then_some(first)
        };
        if let Some(o) = objects
            .iter()
            .find(|o| o["id"] == id)
            .or_else(|| unique("alias"))
            .or_else(|| unique("name"))
        {
            hints[key] =
                json!({"id":o["id"],"name":st(o,"name"),"type":st(o,"type"),"alias":st(o,"alias")});
            row["inputs"][i] = json!(format!("{prefix}:{}", st(o, "id")));
        } else {
            missing += 1;
            if h["id"] == id {
                hints[key] = h.clone();
            }
        }
    }
    if hints != json!({}) {
        row["bindings"] = hints;
    } else if let Some(m) = row.as_object_mut() {
        m.remove("bindings");
    }
    missing
}
