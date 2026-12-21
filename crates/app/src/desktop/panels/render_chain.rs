use super::*;
use std::collections::{BTreeMap, HashMap};

struct Hierarchy<'a> {
    objects: &'a [V],
    by_id: HashMap<&'a str, &'a V>,
}

impl<'a> Hierarchy<'a> {
    fn new(objects: &'a [V]) -> Self {
        Self {
            objects,
            by_id: objects
                .iter()
                .filter(|o| !st(o, "id").is_empty())
                .map(|o| (st(o, "id"), o))
                .collect(),
        }
    }

    fn direct_parent(&self, object: &'a V) -> &'a str {
        let id = st(object, "parentId");
        if id != st(object, "id") && self.by_id.contains_key(id) {
            id
        } else {
            ""
        }
    }

    fn enclosing(&self, object: &'a V, skip: impl Fn(&V) -> bool) -> &'a str {
        let mut parent = self.direct_parent(object);
        for _ in 0..self.objects.len() {
            let Some(o) = self.by_id.get(parent) else {
                break;
            };
            if !skip(o) && o["id"] != object["id"] {
                return parent;
            }
            parent = self.direct_parent(o);
        }
        ""
    }

    fn sort_owner(&self, o: &'a V) -> &'a str {
        self.enclosing(o, |v| v["compositeMode"] == "union")
    }

    fn paint_owner(&self, o: &'a V) -> &'a str {
        self.enclosing(o, |v| !isolated(v))
    }

    fn active(&self, object: &V) -> bool {
        if object["visible"] == false || object["spawned"] == false {
            return false;
        }
        let mut parent = st(object, "parentId");
        for _ in 0..self.objects.len() {
            let Some(o) = self.by_id.get(parent) else {
                break;
            };
            if o["visible"] == false || o["spawned"] == false || n(o, "alpha", 1.) == 0. {
                return false;
            }
            parent = st(o, "parentId");
        }
        true
    }
}

// Mirrors renderer isolation; union children paint in an enclosing pass.
fn isolated(o: &V) -> bool {
    o["type"] == "composite"
        && (o["compositeMode"] == "entity"
            || o["compositeMode"] != "union" && !arr(o, "_passes").is_empty())
}

fn ordered<'a>(objects: impl Iterator<Item = &'a V>, chain: &[V]) -> Vec<&'a V> {
    let mut ranks = HashMap::new();
    for (rank, id) in chain.iter().filter_map(V::as_str).enumerate() {
        ranks.entry(id).or_insert(rank);
    }
    let mut objects = objects.collect::<Vec<_>>();
    objects.sort_by(|a, b| {
        // Match timeline numeric comparison (including equal +0 / -0).
        n(a, "zIndex", 0.)
            .partial_cmp(&n(b, "zIndex", 0.))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                ranks
                    .get(st(a, "id"))
                    .unwrap_or(&usize::MAX)
                    .cmp(ranks.get(st(b, "id")).unwrap_or(&usize::MAX))
            })
    });
    let mut seen = BTreeSet::new();
    objects.retain(|o| !st(o, "id").is_empty() && seen.insert(st(o, "id")));
    objects
}

pub(super) fn repair(setup: &mut V) {
    let objects = arr(setup, "objects");
    let forest = Hierarchy::new(objects);
    let update = |owner, holder: &V| {
        let old = arr(holder, "renderChain");
        let direct = objects.iter().filter(|o| forest.direct_parent(o) == owner);
        let chain = ordered(
            objects
                .iter()
                .filter(|o| forest.direct_parent(o) == owner || forest.sort_owner(o) == owner),
            old,
        );
        (
            json!(chain.iter().map(|o| &o["id"]).collect::<Vec<_>>()),
            json!(
                ordered(direct, old)
                    .iter()
                    .map(|o| &o["id"])
                    .collect::<Vec<_>>()
            ),
        )
    };
    let (root, _) = update("", setup);
    let groups = objects
        .iter()
        .enumerate()
        .filter_map(|(i, holder)| {
            let owner = st(holder, "id");
            (!owner.is_empty()
                && (holder["type"] == "composite"
                    || holder.get("renderChain").is_some()
                    || holder.get("childIds").is_some()
                    || objects.iter().any(|o| forest.direct_parent(o) == owner)))
            .then(|| (i, update(owner, holder)))
        })
        .collect::<Vec<_>>();
    setup["renderChain"] = root;
    for (index, (chain, direct)) in groups {
        let o = &mut setup["objects"][index];
        o["renderChain"] = chain;
        o["childIds"] = direct;
    }
}

fn scope_order<'a>(setup: &'a V, owner: &str) -> Vec<&'a V> {
    let objects = arr(setup, "objects");
    let forest = Hierarchy::new(objects);
    let holder = forest.by_id.get(owner).copied().unwrap_or(setup);
    ordered(
        objects.iter().filter(|o| forest.sort_owner(o) == owner),
        arr(holder, "renderChain"),
    )
}

fn reorder(setup: &mut V, owner: &str, index: usize, dest: usize) -> bool {
    let mut ids = scope_order(setup, owner)
        .iter()
        .map(|o| st(o, "id").to_owned())
        .collect::<Vec<_>>();
    if index >= ids.len() || dest >= ids.len() || index == dest {
        return false;
    }
    ids.swap(index, dest);
    let rank = ids
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect::<HashMap<_, _>>();
    for o in setup["objects"].as_array_mut().into_iter().flatten() {
        if let Some(&i) = rank.get(st(o, "id")) {
            // zIndex takes precedence over the chain, so changing the chain alone won't move a layer.
            o["zIndex"] = json!(i);
        }
    }
    repair(setup);
    true
}

#[derive(Debug, PartialEq)]
struct Paint<'a> {
    owner: &'a str,
    object: &'a V,
}

fn paint_order<'a>(objects: &'a [V]) -> Vec<Paint<'a>> {
    let forest = Hierarchy::new(objects);
    let mut passes = BTreeMap::<&'a str, usize>::new();
    let mut result = Vec::new();
    let mut open = Vec::<&'a V>::new();
    let mut emit = |o: &'a V| {
        let owner = forest.paint_owner(o);
        if !forest.active(o)
            || n(o, "alpha", 1.) == 0.
            || matches!(st(o, "type"), "audio" | "camera" | "light" | "mask")
        {
            return;
        }
        if o["type"] == "composite" && (!isolated(o) || !passes.contains_key(st(o, "id"))) {
            return;
        }
        *passes.entry(owner).or_default() += 1;
        result.push(Paint { owner, object: o });
    };
    for o in objects {
        while open
            .last()
            .is_some_and(|g| !within(objects, o, st(g, "id")))
        {
            emit(open.pop().unwrap());
        }
        if isolated(o) {
            open.push(o);
        } else {
            emit(o);
        }
    }
    for o in open.into_iter().rev() {
        emit(o);
    }
    result
}

// Active clip relationships, not a pixel-coverage or asset-decode test.
pub(super) fn layer_masks(objects: &[V]) -> HashMap<&str, Vec<&V>> {
    let forest = Hierarchy::new(objects);
    let masks = objects
        .iter()
        .filter(|o| {
            o["type"] == "mask"
                && forest.active(o)
                && (!o["aaMaskGroup"].is_string() || n(o, "alpha", 1.) > 0.)
        })
        .collect::<Vec<_>>();
    let mut result = HashMap::new();
    for o in objects
        .iter()
        .filter(|o| !matches!(st(o, "type"), "mask" | "audio" | "light" | "camera"))
    {
        let owner = forest.paint_owner(o);
        for &mask in &masks {
            if arr(mask, "targetIds").iter().any(|id| {
                id.as_str().is_some_and(|id| {
                    forest
                        .by_id
                        .get(id)
                        .is_some_and(|target| forest.paint_owner(target) == owner)
                        && within(objects, o, id)
                })
            }) {
                result
                    .entry(st(o, "id"))
                    .or_insert_with(Vec::new)
                    .push(mask);
            }
        }
    }
    result
}

fn layer_name(o: &V) -> &str {
    match st(o, "name") {
        "" => st(o, "id"),
        name => name,
    }
}

pub(super) fn show(app: &mut Studio, ui: &mut Ui, window: e::Id) -> Option<String> {
    let mut open = ui.data(|data| data.get_temp::<bool>(window).unwrap_or(false));
    if !open {
        return None;
    }
    let mut locate = None;
    let mut command = None;
    let mut fix = false;
    e::Window::new("渲染链与绘制顺序").id(window).open(&mut open).default_width(480.).show(ui.ctx(), |ui| {
        let scene = app.doc.scene();
        let setup = &scene["setup"];
        let frame = evaluate(app.doc.root(), &app.doc.p, scene, app.time, app.setup);
        let forest = Hierarchy::new(&frame.objects);
        let edits_enabled = app.setup && app.playing.is_none();
        ui.weak("从后到前：先绘制底层；实体组先绘制组内内容，再合成到外层。联合组成员可与外层交错。");
        ui.weak(if app.setup { "检查初始布景".into() } else { format!("检查当前时间 {:.3} 秒；回到布景后可编辑链。", app.time / 1000.) });
        e::ScrollArea::vertical().max_height(475.).show(ui, |ui| {
            ui.heading("实际绘制顺序（场景对象）");
            let mut passes = BTreeMap::<&str, Vec<(usize, &V)>>::new();
            for (i, draw) in paint_order(&frame.objects).into_iter().enumerate() {
                passes.entry(draw.owner).or_default().push((i + 1, draw.object));
            }
            if passes.is_empty() {
                ui.weak("当前没有可绘制的场景层");
            }
            for (owner, rows) in passes {
                let name = forest.by_id.get(owner).map_or("场景根", |o| layer_name(o));
                e::CollapsingHeader::new(name).id_salt(("paint", owner)).default_open(true).show(ui, |ui| {
                    for (order, o) in rows {
                        let nested = forest.by_id.get(st(o, "parentId")).filter(|_| st(o, "parentId") != owner);
                        let group = if isolated(o) { " · 组合成" } else { "" };
                        let parent = nested.map_or(String::new(), |o| format!(" · 父组 {}", layer_name(o)));
                        if ui.link(format!("{order:03} · {}{group}{parent}", layer_name(o))).clicked() {
                            locate = Some(st(o, "id").to_owned());
                        }
                    }
                });
            }
            ui.separator();
            ui.heading("初始渲染链");
            ui.add_enabled_ui(edits_enabled, |ui| {
                fix = ui.button("检查并修复异常链").on_hover_text("移除无效或重复条目；补齐遗漏成员，同步子成员列表。不会修改父子关系。").clicked();
                ui.weak("同一排序域内调序；同时更新层级值。较早绘制的层位于下方。");
                let forest = Hierarchy::new(arr(setup, "objects"));
                let scopes = forest.objects.iter().map(|o| forest.sort_owner(o)).collect::<BTreeSet<_>>();
                for owner in scopes {
                    let name = forest.by_id.get(owner).map_or("场景根", |o| layer_name(o));
                    let order = scope_order(setup, owner);
                    e::CollapsingHeader::new(name).id_salt(("edit", owner)).default_open(owner.is_empty()).show(ui, |ui| {
                        for (i, o) in order.iter().enumerate() {
                            ui.push_id(st(o, "id"), |ui| {
                                ui.horizontal(|ui| {
                                    if ui.add_enabled(i > 0, e::Button::new("↑")).on_hover_text("提早绘制").clicked() {
                                        command = Some((owner.to_owned(), i, i - 1));
                                    }
                                    if ui.add_enabled(i + 1 < order.len(), e::Button::new("↓")).on_hover_text("推迟绘制").clicked() {
                                        command = Some((owner.to_owned(), i, i + 1));
                                    }
                                    ui.label(format!("{} · z {}", layer_name(o), n(o, "zIndex", 0.)));
                                });
                            });
                        }
                    });
                }
            });
        });
    });
    ui.data_mut(|data| data.insert_temp(window, open));
    let scene = app.doc.scene_mut();
    if fix {
        repair(&mut scene["setup"]);
        app.status = "已修复渲染链".into();
        app.invalidate_stage();
    } else if let Some((owner, index, dest)) = command
        && reorder(&mut scene["setup"], &owner, index, dest)
    {
        app.invalidate_stage();
    }
    locate
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repair_removes_wrong_duplicates_and_fills_direct_members() {
        let mut setup = json!({"renderChain":["b","obsolete","b","child","a"],"objects":[
            {"id":"a"},{"id":"b"},{"id":"group","type":"composite","renderChain":["a"],"childIds":["obsolete"]},
            {"id":"child","parentId":"group"}, {"id":"orphan","parentId":"obsolete"}
        ]});
        repair(&mut setup);
        assert_eq!(setup["renderChain"], json!(["b", "a", "group", "orphan"]));
        assert_eq!(setup["objects"][2]["renderChain"], json!(["child"]));
        assert_eq!(setup["objects"][2]["childIds"], json!(["child"]));
        let once = setup.clone();
        repair(&mut setup);
        assert_eq!(setup, once);
    }

    #[test]
    fn reorder_respects_effective_union_scope_and_actual_entity_passes() {
        let mut scene = json!({"setup":{"renderChain":["union","entity","root"],"objects":[
            {"id":"union","type":"composite","compositeMode":"union","renderChain":["member"]},
            {"id":"member","parentId":"union","zIndex":8},
            {"id":"entity","type":"composite","compositeMode":"entity","zIndex":3,"renderChain":["inside","off"]},
            {"id":"inside","parentId":"entity","zIndex":100},
            {"id":"off","parentId":"entity","visible":false},
            {"id":"root","zIndex":1}
        ]}});
        assert!(reorder(&mut scene["setup"], "", 3, 1));
        assert_eq!(
            scene["setup"]["renderChain"],
            json!(["union", "member", "entity", "root"])
        );
        assert_eq!(scene["setup"]["objects"][0]["childIds"], json!(["member"]));
        let frame = evaluate(Path::new("."), &V::Null, &scene, 0., true);
        let order = paint_order(&frame.objects)
            .into_iter()
            .map(|p| (st(p.object, "id"), p.owner))
            .collect::<Vec<_>>();
        assert_eq!(
            order,
            [
                ("member", ""),
                ("inside", "entity"),
                ("entity", ""),
                ("root", "")
            ]
        );
        assert!(!reorder(&mut scene["setup"], "entity", 2, 0));
    }

    #[test]
    fn mask_indicators_respect_pass_boundaries_and_active_parts() {
        let objects = json!([
            {"id":"g","type":"composite","compositeMode":"entity"},{"id":"child","parentId":"g"},
            {"id":"union","type":"composite","compositeMode":"union","parentId":"g"},{"id":"in","parentId":"union"},
            {"id":"mask_group","type":"mask","targetIds":["g"]},
            {"id":"mask_child","type":"mask","targetIds":["child","union"]},
            {"id":"off","type":"mask","targetIds":["child"],"spawned":false},
            {"id":"invisible","type":"mask","targetIds":["child"],"aaMaskGroup":"part","alpha":0}
        ]);
        let masks = layer_masks(objects.as_array().unwrap());
        assert_eq!(st(masks["g"][0], "id"), "mask_group");
        assert_eq!(
            masks["child"]
                .iter()
                .map(|o| st(o, "id"))
                .collect::<Vec<_>>(),
            ["mask_child"]
        );
        assert_eq!(st(masks["in"][0], "id"), "mask_child");
    }
}
