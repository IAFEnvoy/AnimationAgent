use super::*;

type Artwork = BTreeMap<String, String>;

struct Instance<'a> {
    leaf: &'a Leaf,
    artwork: Option<Artwork>,
}

fn instances<'a>(scene: &V, leaves: &'a [Leaf]) -> BTreeMap<usize, Instance<'a>> {
    let objects = arr(&scene["setup"], "objects");
    let mut instances = BTreeMap::new();
    for leaf in leaves {
        if leaf.item.is_empty() || leaf.source.is_empty() || leaf.owner.is_empty() {
            continue;
        }
        let instance = instances
            .entry(leaf.owner_index)
            .or_insert_with(|| Instance {
                leaf,
                artwork: Some(BTreeMap::new()),
            });
        if let Some(artwork) = &mut instance.artwork {
            let baseline = st(&objects[leaf.index], "aaArtworkBase");
            if baseline.is_empty() || artwork.insert(leaf.path.clone(), baseline.into()).is_some() {
                instance.artwork = None;
            }
        }
    }
    instances
}

#[derive(PartialEq, Eq)]
struct Origin {
    source: String,
    identity: String,
    symbol: String,
    artwork: Artwork,
}

#[derive(Default)]
pub(super) struct Candidates(HashMap<String, Option<Origin>>);

impl Candidates {
    pub(super) fn add(&mut self, scene: &V, leaves: &[Leaf]) {
        for Instance { leaf, artwork } in instances(scene, leaves).into_values() {
            let origin = artwork.map(|artwork| Origin {
                source: leaf.source.clone(),
                identity: leaf.identity.clone(),
                symbol: leaf.symbol.clone(),
                artwork,
            });
            match self.0.entry(leaf.item.clone()) {
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(origin);
                }
                std::collections::hash_map::Entry::Occupied(mut slot) => {
                    if slot.get() != &origin {
                        slot.insert(None);
                    }
                }
            }
        }
    }

    pub(super) fn offer(
        &self,
        plan: &mut Plan,
        matched: &mut BTreeSet<(String, String)>,
        source_files: &BTreeSet<String>,
        scene: &V,
        leaves: &[Leaf],
        [e, s]: [usize; 2],
    ) -> BTreeSet<usize> {
        let mut offered = BTreeSet::new();
        let objects = arr(&scene["setup"], "objects");
        for (owner, Instance { leaf, artwork }) in instances(scene, leaves) {
            let Some(Some(origin)) = self.0.get(&leaf.item) else {
                continue;
            };
            if source_files.contains(&leaf.source) || artwork.as_ref() != Some(&origin.artwork) {
                continue;
            }
            offered.insert(owner);
            matched.extend(
                origin
                    .artwork
                    .keys()
                    .map(|path| (origin.identity.clone(), path.clone())),
            );
            plan.rebindings.push(Rebind {
                row: plan.rows.len(),
                target: [e, s, owner],
                source: origin.source.clone(),
            });
            plan.rows.push((
                format!(
                    "重绑定来源：第{}集 / {} / {} [{}] → 所选文件中的 {}（仅更新来源）",
                    e + 1,
                    st(scene, "title"),
                    st(&objects[owner], "name"),
                    leaf.owner,
                    origin.symbol,
                ),
                Some(false),
            ));
        }
        offered
    }
}

pub(super) struct Rebind {
    row: usize,
    target: [usize; 3],
    source: String,
}

impl Rebind {
    pub(super) fn apply(&self, project: &mut V, choices: &[bool]) -> bool {
        if !choices.get(self.row).copied().unwrap_or(false) {
            return false;
        }
        let [e, s, owner] = self.target;
        project["episodes"][e]["scenes"][s]["setup"]["objects"][owner]["aaXflSource"] =
            json!(self.source);
        true
    }
}
