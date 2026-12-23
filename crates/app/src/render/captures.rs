use super::*;
use crate::effects::{Input, ObjectInput};
use std::collections::{BTreeMap, BTreeSet};

// Only graph-after captures depend on other captures. A group includes the
// references of its descendants, regardless of their scene paint order.
fn schedule(
    f: &Frame,
    edges: &[(String, ObjectInput)],
    warnings: &mut Vec<String>,
) -> Vec<ObjectInput> {
    let mut deps = BTreeMap::<ObjectInput, BTreeSet<ObjectInput>>::new();
    for (_, target) in edges {
        deps.entry(target.clone()).or_default();
    }
    if deps.keys().any(|t| t.post) {
        let parents: HashMap<_, _> = f
            .objects
            .iter()
            .map(|v| (st(v, "id"), st(v, "parentId")))
            .collect();
        for (owner, input) in edges {
            let mut current = owner.as_str();
            for _ in 0..parents.len() {
                if current.is_empty() {
                    break;
                }
                if let Some(needs) = deps.get_mut(&ObjectInput {
                    post: true,
                    id: current.to_owned(),
                }) {
                    needs.insert(input.clone());
                }
                let Some(&parent) = parents.get(current) else {
                    break;
                };
                current = parent;
            }
        }
    }
    let mut order = Vec::new();
    while !deps.is_empty() {
        if let Some(ready) = deps
            .iter()
            .find(|(_, needs)| needs.is_empty())
            .map(|(k, _)| k.clone())
        {
            deps.remove(&ready);
            for needs in deps.values_mut() {
                needs.remove(&ready);
            }
            order.push(ready);
            continue;
        }
        // Walk one blocked chain without recursion. Skip just the cycle,
        // leaving downstream consumers free to render with transparent inputs.
        let mut path = Vec::new();
        let mut cur = deps.keys().next().unwrap().clone();
        loop {
            if let Some(start) = path.iter().position(|k| k == &cur) {
                let cycle = &path[start..];
                let names = cycle
                    .iter()
                    .chain([&cur])
                    .map(|k| k.id.as_str())
                    .collect::<Vec<_>>();
                warnings.push(format!(
                    "渲染图循环依赖 {}，请改用图前输入或上一帧",
                    names.join(" → ")
                ));
                for k in cycle {
                    deps.remove(k);
                    for needs in deps.values_mut() {
                        needs.remove(k);
                    }
                }
                break;
            }
            path.push(cur.clone());
            cur = deps[&cur].first().unwrap().clone();
        }
    }
    order
}
impl Renderer {
    pub fn draw(&mut self, root: &Path, p: &V, f: &Frame) {
        if let Some(pass) = &mut self.transition {
            pass.composed = false;
        }
        self.playback.cursor = None;
        self.filters.objects.clear();
        let mut edges = Vec::new();
        for obj in &f.objects {
            for effect in arr(obj, "_passes") {
                let q = &effect["_effectParams"];
                if q["profile"] == "graph"
                    && let Ok(fx) = self.registry().resolve(q)
                    && let Ok(plan) = fx.graph.plan(&q["nodes"])
                {
                    for input in plan.nodes.into_iter().flatten() {
                        if let Input::Object(id) = input {
                            edges.push((st(obj, "id").to_owned(), id));
                        }
                    }
                }
            }
        }
        let mut warnings = vec![];
        for target in schedule(f, &edges, &mut warnings) {
            let id = target.id.as_str();
            let Some(selected) = f.objects.iter().find(|v| v["id"] == id) else {
                warnings.push(format!("渲染图缺少场景对象 {id}"));
                continue;
            };
            let mut isolated = f.clone();
            isolated.subtitle.clear();
            isolated.objects.retain_mut(|obj| {
                let k = st(obj, "id");
                if !within(&f.objects, obj, id)
                    && !within(&f.objects, selected, k)
                    && !matches!(st(obj, "type"), "mask" | "light")
                {
                    return false;
                }
                if !within(&f.objects, obj, id) && within(&f.objects, selected, k) {
                    obj["type"] = json!("composite");
                    obj["compositeMode"] = json!("union");
                }
                if (!target.post || !within(&f.objects, obj, id))
                    && let Some(passes) = obj["_passes"].as_array_mut()
                {
                    passes.retain(|e| e["_effectParams"]["profile"] != "graph");
                }
                true
            });
            let mut temp = texture(&self.device, self.target.width(), self.target.height());
            std::mem::swap(&mut temp, &mut self.target);
            self.draw_layers(root, p, &isolated, true);
            std::mem::swap(&mut temp, &mut self.target);
            if !self.warning.is_empty() {
                warnings.push(self.warning.clone());
            }
            self.filters.objects.insert(target, temp);
        }
        self.draw_layers(root, p, f, false);
        self.filters.objects.clear();
        if !warnings.is_empty() {
            if !self.warning.is_empty() {
                warnings.push(self.warning.clone());
            }
            self.warning = warnings.join(" · ");
        }
    }
}
