use super::*;
use crate::document::Document;
use std::{path::PathBuf, sync::Arc};

const FIELDS: [&str; 3] = ["alias", "animations", "initialAnimations"];

#[derive(Clone, PartialEq)]
pub(super) struct Content {
    pub owner: V,
    pub presets: V,
}
impl Content {
    fn read(d: &Document, i: usize) -> Self {
        Self {
            owner: FIELDS
                .into_iter()
                .filter_map(|k| Some((k.to_owned(), d.objs()[i].get(k)?.clone())))
                .collect::<serde_json::Map<_, _>>()
                .into(),
            presets: d.p["customPresetAnimations"].clone(),
        }
    }
}

#[derive(Clone)]
pub(super) struct Draft {
    pub token: String,
    path: PathBuf,
    episode: V,
    scene: V,
    pub owner: String,
    pub base: Content,
    pub data: Content,
    // Share immutable snapshots across panel and timeline passes.
    undo: Vec<Arc<Content>>,
    redo: Vec<Arc<Content>>,
    last_gesture: Option<u64>,
    pub revision: u64,
}
impl Draft {
    pub fn new(d: &Document, i: usize) -> Self {
        let data = Content::read(d, i);
        Self {
            token: uid(),
            path: d.path.clone(),
            episode: d.p["episodes"][d.ep]["id"].clone(),
            scene: d.scene()["id"].clone(),
            owner: st(&d.objs()[i], "id").into(),
            base: data.clone(),
            data,
            undo: vec![],
            redo: vec![],
            last_gesture: None,
            revision: 0,
        }
    }
    pub fn index(&self, d: &Document) -> Option<usize> {
        if self.path != d.path
            || self.episode != d.p["episodes"][d.ep]["id"]
            || self.scene != d.scene()["id"]
        {
            return None;
        }
        d.objs().iter().position(|o| o["id"] == self.owner)
    }
    pub fn dirty(&self) -> bool {
        self.data != self.base
    }
    pub fn record(&mut self, before: Content, gesture: Option<u64>) {
        if before == self.data {
            return;
        }
        if gesture.is_none() || self.last_gesture != gesture {
            if self.undo.len() >= 50 {
                self.undo.remove(0);
            }
            self.undo.push(Arc::new(before));
        }
        self.last_gesture = gesture;
        self.redo.clear();
        self.revision += 1;
    }
    pub fn undoable(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn redoable(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn history(&mut self, redo: bool) -> bool {
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let Some(next) = from.pop() else { return false };
        to.push(Arc::new(std::mem::replace(
            &mut self.data,
            Arc::unwrap_or_clone(next),
        )));
        self.last_gesture = None;
        self.revision += 1;
        true
    }
    /// Only write edited fields, and reject concurrent edits to those fields before writing any.
    pub fn apply(&self, d: &mut Document) -> Result<()> {
        let i = self.index(d).context("草稿所属场景或对象已切换")?;
        let live = Content::read(d, i);
        for k in FIELDS {
            ensure!(
                self.data.owner.get(k) == self.base.owner.get(k)
                    || live.owner.get(k) == self.base.owner.get(k)
                    || live.owner.get(k) == self.data.owner.get(k),
                "原对象的动画数据已变化，无法覆盖；请保留或放弃草稿"
            );
        }
        ensure!(
            self.data.presets == self.base.presets
                || live.presets == self.base.presets
                || live.presets == self.data.presets,
            "工程预设已变化，无法覆盖"
        );
        let owner = &mut d.scene_mut()["setup"]["objects"][i];
        for k in FIELDS {
            if self.data.owner.get(k) != self.base.owner.get(k) {
                if let Some(v) = self.data.owner.get(k) {
                    owner[k] = v.clone();
                } else if let Some(map) = owner.as_object_mut() {
                    map.remove(k);
                }
            }
        }
        if self.data.presets != self.base.presets {
            d.p["customPresetAnimations"] = self.data.presets.clone();
        }
        Ok(())
    }
}

pub(super) fn unique_name(owner: &V, base: &str) -> String {
    let used = |name: &str| {
        owner["animations"]
            .as_object()
            .is_some_and(|m| m.values().any(|a| a["name"] == name))
    };
    if !used(base) {
        return base.into();
    }
    (2..)
        .map(|i| format!("{base} {i}"))
        .find(|s| !used(s))
        .unwrap()
}

pub(super) fn duplicate(owner: &mut V, key: &str) -> Option<String> {
    let mut copy = owner["animations"].get(key)?.clone();
    let id = uid();
    copy["name"] = json!(unique_name(owner, &format!("{} 副本", st(&copy, "name"))));
    copy["id"] = json!(id);
    copy["origin"] = json!("user");
    copy["createdAt"] = json!(now());
    copy["updatedAt"] = copy["createdAt"].clone();
    owner["animations"][&id] = copy;
    Some(id)
}

pub(super) fn starts_mut(owner: &mut V) -> &mut Vec<V> {
    if !owner["initialAnimations"].is_array() {
        owner["initialAnimations"] = json!([]);
    }
    owner["initialAnimations"].as_array_mut().unwrap()
}
