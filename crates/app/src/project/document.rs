use crate::{editor::*, timeline::*};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

#[derive(Default)]
pub struct Document {
    pub path: PathBuf,
    pub import_only: bool,
    pub warnings: Vec<String>,
    pub p: V,
    base: V,
    pub ep: usize,
    pub sc: usize,
    pub object: String,
    pub block: usize,
    pub undo: Vec<V>,
    pub redo: Vec<V>,
}
pub fn push(map: &mut V, key: &str, value: V) {
    if !map[key].is_array() {
        map[key] = json!([])
    }
    map[key].as_array_mut().unwrap().push(value)
}
pub(super) fn remap(v: &mut V, ids: &HashMap<String, String>) {
    match v {
        V::String(s) => {
            if let Some(new) = ids.get(s) {
                *s = new.clone()
            }
        }
        V::Object(m) if m.get("type").and_then(V::as_str) == Some(crate::effects::PLUGIN) => {
            // Graph names and plugin IDs are local symbols, never scene object IDs.
            if let Some(nodes) = m.get_mut("nodes") {
                crate::effects::links::visit(nodes, |row| {
                    for i in 0..arr(row, "inputs").len() {
                        if let Some((prefix, id)) =
                            row["inputs"][i].as_str().and_then(|s| s.split_once(':'))
                            && matches!(prefix, "@object" | "@post")
                            && let Some(new) = ids.get(id)
                        {
                            row["inputs"][i] = json!(format!("{prefix}:{new}"));
                            if row["bindings"][i.to_string()].is_object() {
                                row["bindings"][i.to_string()]["id"] = json!(new);
                            }
                        }
                    }
                });
            }
        }
        V::Object(m) => {
            for (k, val) in m {
                if !matches!(
                    k.as_str(),
                    "content" | "text" | "name" | "refId" | "alias" | "url" | "title"
                ) {
                    remap(val, ids)
                }
            }
        }
        V::Array(a) => {
            for val in a {
                remap(val, ids)
            }
        }
        _ => {}
    }
}
pub fn object(kind: &str, name: &str, x: f32, y: f32) -> V {
    let mut v = json!({"id":uid(),"name":name,"alias":name,"type":kind,"refId":"","x":x,"y":y,"width":300,"height":220,"scaleX":1,"scaleY":1,"rotation":0,"alpha":1,"zIndex":1,"flipX":false,"visible":true,"spawned":true,"receiveLighting":true});
    let extra = match kind {
        "text" => {
            json!({"content":"双击图层编辑文字","fontSize":56,"fontFamily":"Microsoft YaHei","fontWeight":"bold","fontStyle":"normal","color":"#ffffff","align":"center","wordWrap":true,"wordWrapWidth":780,"width":780,"height":150,"stroke":"#131625","strokeThickness":2})
        }
        "audio" => json!({"playbackState":"play","volume":1,"loop":false,"fadeIn":0,"fadeOut":0}),
        "light" => {
            json!({"lightType":"point","lightColor":"#ffe6a9","lightIntensity":1,"lightRadius":520})
        }
        "mask" => json!({"shape":"ellipse","mode":"inside_visible","targetIds":[]}),
        "composite" => {
            json!({"childIds":[],"compositeLocked":false,"compositeMode":"entity","renderChain":[]})
        }
        "screen_effect" => {
            json!({"effectClass":"iris","params":{"baseColor":"#101321","holeShape":"circle","holeCenterX":0,"holeCenterY":0,"holeWidth":1000,"holeHeight":800,"openRatio":1,"feather":10}})
        }
        "symbol" => json!({"materials":[]}),
        _ => json!({}),
    };
    v.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    v
}
pub(crate) fn project_hash(project: &V) -> String {
    format!("{:x}", Sha256::digest(serde_json::to_vec(project).unwrap_or_default()))
}

fn validate_import_candidate(project: &V) -> Result<()> {
    ensure!(
        project["meta"]["version"]
            .as_str()
            .is_some_and(|version| version == "1.0.0" || version.starts_with("2.")),
        "候选工程版本无效"
    );
    let episodes = project["episodes"].as_array().context("候选工程缺少 episodes")?;
    let mut episode_ids = HashSet::new();
    let mut scene_ids = HashSet::new();
    for episode in episodes {
        ensure!(
            episode_ids.insert(id(episode)?.to_owned()),
            "候选工程分集 ID 重复"
        );
        for scene in episode["scenes"]
            .as_array()
            .context("候选工程缺少 scenes")?
        {
            ensure!(
                scene_ids.insert(id(scene)?.to_owned()),
                "候选工程场景 ID 重复"
            );
            super::editor::validate(scene)?;
        }
    }
    super::screenplay::mapping_of(project)?;
    Ok(())
}

impl Document {
    pub fn open(path: &Path) -> Result<Self> {
        let path = path.canonicalize()?;
        let p = load(&path)?;
        let warnings = if crate::package::native(&path) {
            let index = crate::package::index(&path)?;
            ensure!(
                crate::package::refs(&p, None, &index)?
                    .into_iter()
                    .eq(index.keys().cloned()),
                "工程素材清单不匹配"
            );
            crate::package::check(path.parent().unwrap(), &index)
        } else {
            vec![]
        };
        for s in scenes(&p) {
            ensure!(
                s["setup"].is_object() && s["script"].is_array(),
                "场景缺少 setup 或 script"
            )
        }
        Ok(Self {
            warnings,
            path,
            p: p.clone(),
            base: p,
            ..Default::default()
        })
    }
    pub fn root(&self) -> &Path {
        self.path.parent().unwrap_or(Path::new("."))
    }
    pub fn accept_changes(&mut self) -> Result<()> {
        self.save()?;
        let _lock = lock(&self.path)?;
        let disk = load(&self.path)?;
        ensure!(disk == self.base, "工程已变更，请刷新");
        let mut index = crate::package::Index::new();
        for name in crate::package::refs(
            &disk,
            Some(self.root()),
            &crate::package::index(&self.path)?,
        )? {
            let f = crate::render::resolve(self.root(), &name)?;
            index.insert(name, crate::package::fingerprint(&f)?);
        }
        crate::package::persist(&self.path, &disk, &index, true)?;
        self.warnings.clear();
        Ok(())
    }
    pub fn asset_path(&self) -> PathBuf {
        self.path.clone()
    }
    pub fn scene(&self) -> &V {
        &self.p["episodes"][self.ep]["scenes"][self.sc]
    }
    pub fn scene_mut(&mut self) -> &mut V {
        &mut self.p["episodes"][self.ep]["scenes"][self.sc]
    }
    pub fn objs(&self) -> &[V] {
        arr(&self.scene()["setup"], "objects")
    }
    pub fn selected(&self) -> Option<usize> {
        self.objs().iter().position(|o| o["id"] == self.object)
    }
    pub fn select(&mut self, e: usize, s: usize) {
        self.ep = e;
        self.sc = s;
        self.object.clear();
        self.block = 0;
    }
    pub fn dirty(&self) -> bool {
        self.p != self.base
    }
    pub fn open_desktop(path: &Path) -> Result<Self> {
        let mut doc = Self::open(path)?;
        if !crate::package::native(path) {
            doc.import_only = true;
        }
        Ok(doc)
    }
    pub fn screenplay_snapshot(&self) -> super::screenplay::ProjectSnapshot {
        super::screenplay::ProjectSnapshot {
            path: self.path.clone(),
            name: self.p["meta"]["name"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            project: self.p.clone(),
            current_hash: project_hash(&self.p),
            base_hash: project_hash(&self.base),
        }
    }

    /// Apply a previewed screenplay import as one history step. The caller must
    /// have built `candidate` from the same current in-memory project hash. The
    /// disk is rechecked under the project lock immediately before the atomic
    /// replacement, and any mismatch leaves the in-memory document untouched.
    pub(crate) fn commit_screenplay_import(
        &mut self,
        expected_path: &Path,
        expected_current_hash: &str,
        expected_base_hash: &str,
        candidate: V,
    ) -> Result<()> {
        ensure!(!self.import_only, "请先将FAA工程文件另存为 .aaproj 后再导入剧本设计");
        ensure!(self.path.as_os_str().len() > 0, "当前没有工程文件");
        ensure!(
            self.path.canonicalize()? == expected_path.canonicalize()?,
            "当前工程已切换，请重新打开导入预览"
        );
        ensure!(
            project_hash(&self.p) == expected_current_hash,
            "工程在预览后发生了变化，请刷新预览"
        );
        ensure!(candidate != self.p, "没有需要导入的变化");
        validate_import_candidate(&candidate)?;
        let root = self.root().to_owned();
        let prior = self.p.clone();
        let mut written = false;
        transact(&self.path, Some(&root), |disk| {
            let disk_hash = project_hash(disk);
            ensure!(
                disk_hash == expected_base_hash || disk_hash == expected_current_hash,
                "工程在预览后发生了外部修改，请刷新预览"
            );
            *disk = candidate.clone();
            written = true;
            Ok(())
        })?;
        if !written {
            bail!("工程未被写入");
        }
        if self.undo.len() >= 40 {
            self.undo.remove(0);
        }
        self.undo.push(prior);
        self.redo.clear();
        self.p = load(&self.path)?;
        self.base = self.p.clone();
        self.normalize();
        Ok(())
    }

    pub fn convert(&mut self) -> Result<()> {
        if !self.import_only {
            return Ok(());
        }
        let mut dest = self.path.with_extension("aaproj");
        if dest.exists() {
            dest = self.path.with_file_name(format!(
                "{}-{}.aaproj",
                self.path.file_stem().unwrap().to_string_lossy(),
                uid()
            ));
        }
        ensure!(
            load(&self.path)? == self.base,
            "FAA工程文件已在外部修改，请另存新工程"
        );
        let mut copy = self.p.clone();
        sync_legacy(&mut copy)?;
        crate::package::write(&dest, &copy, Some(self.root()), false)?;
        let copy = load(&dest)?;
        self.path = dest.canonicalize()?;
        if self.dirty() {
            self.undo.push(self.base.clone());
            self.redo.clear();
        }
        self.p = copy.clone();
        self.base = copy;
        self.import_only = false;
        Ok(())
    }
    pub fn save(&mut self) -> Result<()> {
        if !self.dirty() {
            return Ok(());
        }
        if self.import_only {
            return self.convert();
        }
        let old = self.base.clone();
        let mut merged = self.p.clone();
        let mut prior = old.clone();
        transact(&self.path, None, |disk| {
            if *disk != old {
                // Merge independent scene changes, reject conflicting edits to a shared field.
                for s in scenes(disk) {
                    let key = id(s)?;
                    let src = scene(&old, key)?;
                    if s != src {
                        let dst = merged["episodes"]
                            .as_array_mut()
                            .context("分集丢失")?
                            .iter_mut()
                            .flat_map(|e| e["scenes"].as_array_mut().into_iter().flatten())
                            .find(|v| v["id"] == key)
                            .context("场景被删除")?;
                        ensure!(
                            dst == src || dst == s,
                            "场景 {key} 有外部修改，请另存副本或重新打开"
                        );
                        *dst = s.clone();
                    }
                }
                let mut stripped = disk.clone();
                for e in stripped["episodes"].as_array_mut().unwrap() {
                    for s in e["scenes"].as_array_mut().unwrap() {
                        *s = scene(&old, id(s)?)?.clone();
                    }
                }
                if old["screenplays"].is_object() {
                    stripped["screenplays"] = old["screenplays"].clone();
                }
                ensure!(stripped == old, "项目结构已在外部修改");
            }
            prior = disk.clone();
            *disk = merged.clone();
            Ok(())
        })?;
        if self.undo.len() >= 40 {
            self.undo.remove(0);
        }
        if prior != old {
            self.undo.clear();
        }
        self.undo.push(prior);
        self.redo.clear();
        self.p = load(&self.path)?;
        self.base = self.p.clone();
        Ok(())
    }
    pub(crate) fn install_merge(&mut self, next: V) {
        let selected = self.scene()["id"].clone();
        if self.undo.len() >= 40 {
            self.undo.remove(0);
        }
        self.undo
            .push(std::mem::replace(&mut self.base, next.clone()));
        self.redo.clear();
        self.p = next;
        self.warnings.clear();
        for (i, episode) in arr(&self.p, "episodes").iter().enumerate() {
            if let Some(j) = arr(episode, "scenes")
                .iter()
                .position(|s| s["id"] == selected)
            {
                self.ep = i;
                self.sc = j;
                break;
            }
        }
        self.normalize();
    }
    pub fn reload(&mut self) -> Result<()> {
        ensure!(!self.dirty(), "当前有未保存的更改");
        let next = Self::open_desktop(&self.path)?;
        self.warnings = next.warnings;
        self.p = next.p;
        self.base = next.base;
        self.undo.clear();
        self.redo.clear();
        self.normalize();
        Ok(())
    }
    pub fn normalize(&mut self) {
        self.ep = self
            .ep
            .min(arr(&self.p, "episodes").len().saturating_sub(1));
        self.sc = self.sc.min(
            arr(&self.p["episodes"][self.ep], "scenes")
                .len()
                .saturating_sub(1),
        );
        self.block = self
            .block
            .min(arr(self.scene(), "script").len().saturating_sub(1));
        if self.selected().is_none() {
            self.object.clear();
        }
    }
    pub fn accepted(&mut self, changes: &[(V, V)]) -> Result<()> {
        let next = load(&self.path)?;
        let mut prior = next.clone();
        for (before, after) in changes {
            for e in prior["episodes"].as_array_mut().unwrap() {
                for s in e["scenes"].as_array_mut().unwrap() {
                    if s == after {
                        *s = before.clone()
                    }
                }
            }
        }
        self.undo.push(prior);
        self.redo.clear();
        self.p = next.clone();
        self.base = next;
        self.normalize();
        Ok(())
    }
    pub fn history(&mut self, redo: bool) -> Result<()> {
        self.save()?;
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let next = from.last().context("没有更多记录")?;
        transact(&self.path, None, |disk| {
            ensure!(*disk == self.base, "有外部修改，不能覆盖");
            *disk = next.clone();
            Ok(())
        })?;
        from.pop();
        to.push(self.base.clone());
        self.p = load(&self.path)?;
        self.base = self.p.clone();
        self.normalize();
        Ok(())
    }
    pub fn add_scene(&mut self, copy: bool) {
        if arr(&self.p, "episodes").is_empty() {
            push(&mut self.p, "episodes", episode(&uid(), 1));
            self.ep = 0;
        }
        let mut s = if copy && !self.scene().is_null() {
            self.scene().clone()
        } else {
            blank(&uid(), "新场景")
        };
        s["id"] = json!(uid());
        if copy {
            s["title"] = json!(format!("{} · 副本", st(&s, "title")))
        }
        let ep = &mut self.p["episodes"][self.ep];
        push(ep, "scenes", s);
        let idx = arr(ep, "scenes").len() - 1;
        self.select(self.ep, idx)
    }
    pub fn insert(&mut self, mut o: V) {
        let z = self
            .objs()
            .iter()
            .map(|a| n(a, "zIndex", 0.))
            .fold(0f32, f32::max);
        o["zIndex"] = json!(if o["type"] == "background" {
            -100.
        } else {
            z + 1.
        });
        self.object = st(&o, "id").to_string();
        let setup = &mut self.scene_mut()["setup"];
        if !setup["renderChain"].is_array() {
            setup["renderChain"] = json!(
                arr(setup, "objects")
                    .iter()
                    .map(|a| &a["id"])
                    .collect::<Vec<_>>()
            );
        }
        push(setup, "renderChain", o["id"].clone());
        push(setup, "objects", o);
    }
    pub fn make(&mut self, kind: &str, name: &str) -> V {
        let c = &self.scene()["setup"]["camera"];
        let mut o = object(kind, name, n(c, "x", 3360.), n(c, "y", 1400.));
        if kind == "mask" && !self.object.is_empty() {
            o["targetIds"] = json!([self.object]);
        }
        o
    }
    pub fn duplicate(&mut self, i: usize) {
        let mut o = self.objs()[i].clone();
        o["x"] = json!(n(&o, "x", 0.) + 48.);
        o["name"] = json!(format!("{} 副本", st(&o, "name")));
        o["alias"] = o["name"].clone();
        let original = st(&self.objs()[i], "id");
        o["id"] = json!(original);
        o.as_object_mut().unwrap().remove("parentId");
        let mut objects = vec![o];
        objects.extend(
            self.objs()
                .iter()
                .filter(|v| v["id"] != original && within(self.objs(), v, original))
                .cloned(),
        );
        let parent = self
            .objs()
            .iter()
            .position(|v| v["id"] == self.objs()[i]["parentId"]);
        self.instantiate(&json!({"objects":objects,"renderChain":[original]}));
        if let Some(parent) = parent
            && let Some(copy) = self.selected()
        {
            let id = json!(self.object);
            let setup = &mut self.scene_mut()["setup"];
            setup["objects"][copy]["parentId"] = setup["objects"][parent]["id"].clone();
            setup["renderChain"]
                .as_array_mut()
                .unwrap()
                .retain(|v| *v != id);
            for field in ["childIds", "renderChain"] {
                push(&mut setup["objects"][parent], field, id.clone());
            }
        }
    }
    pub fn remove_object(&mut self, i: usize) -> Result<()> {
        let key = &self.objs()[i]["id"];
        ensure!(
            !arr(self.scene(), "script")
                .iter()
                .any(|b| &b["instanceId"] == key),
            "该角色有对白，请先更换说话人"
        );
        ensure!(
            !self.objs().iter().any(|v| &v["parentId"] == key),
            "请先解组"
        );
        let key = key.clone();
        let s = self.scene_mut();
        let setup = &mut s["setup"];
        setup["objects"].as_array_mut().unwrap().remove(i);
        if let Some(chain) = setup["renderChain"].as_array_mut() {
            chain.retain(|x| x != &key)
        }
        for obj in setup["objects"].as_array_mut().unwrap() {
            for k in ["targetIds", "childIds", "renderChain"] {
                if let Some(a) = obj.get_mut(k).and_then(V::as_array_mut) {
                    a.retain(|x| x != &key)
                }
            }
        }
        for b in s["script"].as_array_mut().unwrap() {
            if let Some(a) = b.get_mut("actions").and_then(V::as_array_mut) {
                a.retain(|x| x["target"] != key)
            }
        }
        self.object.clear();
        Ok(())
    }
    pub fn import(&mut self, path: &Path, kind: &str) -> Result<()> {
        let ext = path
            .extension()
            .and_then(|x| x.to_str())
            .context("缺少后缀")?
            .to_ascii_lowercase();
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        let k = if matches!(ext.as_str(), "mp3" | "wav" | "ogg" | "flac" | "m4a" | "aac") {
            "audio"
        } else {
            kind
        };
        let size = if k != "audio" {
            Some(image::image_dimensions(path)?)
        } else {
            None
        };
        let url = crate::package::relative(self.root(), path)?;
        let key = uid();
        let mut a =
            json!({"name":name,"id":key,"url":url,"type":"static","createdAt":now(),"tags":[]});
        match k {
            "audio" => {
                a["type"] = json!("sfx");
                push(&mut self.p["assets"], "sounds", a);
            }
            "background" => push(&mut self.p["assets"], "backgrounds", a),
            "prop" => push(&mut self.p["assets"], "props", a),
            "expression" => {
                self.p["expressions"][&key] = json!({"name":name,"id":key,"defaultFrame":{"id":uid(),"url":url},"speakingFrames":[],"anchor":{"x":0.5,"y":0.5},"speakingFps":12,"speakingLoop":true,"flipHorizontal":false,"tags":[],"createdAt":now()})
            }
            _ => bail!("未知素材"),
        }
        let mut o = self.make(k, &name);
        o["refId"] = json!(key);
        if let Some((w, h)) = size {
            let factor = if k == "background" {
                (1456. / w as f32).max(819. / h as f32)
            } else {
                (540. / w.max(h) as f32).min(1.)
            };
            o["width"] = json!(w as f32 * factor);
            o["height"] = json!(h as f32 * factor);
        }
        self.insert(o);
        Ok(())
    }
    pub fn instantiate(&mut self, t: &V) {
        let ids: HashMap<String, String> = arr(t, "objects")
            .iter()
            .map(|o| (st(o, "id").to_string(), uid()))
            .collect();
        let mut objects = arr(t, "objects").to_vec();
        objects.sort_by_key(|v| {
            arr(t, "renderChain")
                .iter()
                .position(|id| id == &v["id"])
                .unwrap_or(usize::MAX)
        });
        let mut selected = None;
        for mut o in objects {
            let root = st(&o, "parentId").is_empty();
            if root && (selected.is_none() || o["id"] == t["rootCompositeId"]) {
                selected = ids.get(st(&o, "id")).cloned();
            }
            let character = root && o["id"] == t["rootCompositeId"] && t["id"].is_string();
            remap(&mut o, &ids);
            if character {
                o["extraInfo"] = json!({"kind":"character","characterId":t["id"]});
                let camera = &self.scene()["setup"]["camera"];
                o["x"] = json!(n(camera, "x", 3360.));
                o["y"] = json!(n(camera, "y", 1400.));
            }
            if root {
                self.insert(o)
            } else {
                push(&mut self.scene_mut()["setup"], "objects", o)
            }
        }
        if let Some(id) = selected {
            self.object = id
        }
    }
    pub fn reparent(&mut self, index: usize, parent: &str) -> Result<()> {
        let objects = self.objs();
        let obj = &objects[index];
        if st(obj, "parentId") == parent {
            return Ok(());
        }
        let key = obj["id"].clone();
        let target = objects
            .iter()
            .position(|v| v["id"] == parent && v["type"] == "composite");
        let world = world_transform(objects, index);
        let local = if let Some(i) = target {
            ensure!(
                !within(objects, &objects[i], st(obj, "id")),
                "不能将组合移入自身或其子组"
            );
            let m = world_transform(objects, i);
            ensure!((m.0 * m.4 - m.1 * m.3).abs() > 1e-10, "父组合缩放为零");
            m.inv().mul(world)
        } else {
            ensure!(parent.is_empty(), "父组合不存在");
            world
        };
        let setup = &mut self.scene_mut()["setup"];
        if let Some(chain) = setup.get_mut("renderChain").and_then(V::as_array_mut) {
            chain.retain(|v| *v != key);
        }
        for v in setup["objects"].as_array_mut().unwrap() {
            for field in ["childIds", "renderChain"] {
                if let Some(chain) = v.get_mut(field).and_then(V::as_array_mut) {
                    chain.retain(|v| *v != key);
                }
            }
        }
        let obj = &mut setup["objects"][index];
        local.apply_to(obj);
        if let Some(i) = target {
            obj["parentId"] = json!(parent);
            for field in ["childIds", "renderChain"] {
                push(&mut setup["objects"][i], field, key.clone());
            }
        } else {
            obj.as_object_mut().unwrap().remove("parentId");
            push(setup, "renderChain", key);
        }
        Ok(())
    }
    pub fn group(&mut self, ids: &[String]) -> Result<()> {
        let objs = self.objs();
        let selected = objs
            .iter()
            .filter(|v| ids.iter().any(|k| v["id"] == *k))
            .collect::<Vec<_>>();
        ensure!(
            !ids.is_empty() && selected.len() == ids.len(),
            "勾选图层已变化，请重新选择"
        );
        let parent = st(selected[0], "parentId").to_owned();
        ensure!(
            selected.iter().all(|o| st(o, "parentId") == parent),
            "请勾选同一个父级中的图层"
        );
        let index = objs.iter().position(|v| v["id"] == parent);
        ensure!(parent.is_empty() || index.is_some(), "找不到父组合");
        let center =
            |axis| selected.iter().map(|o| n(o, axis, 0.)).sum::<f32>() / selected.len() as f32;
        let (x, y) = (center("x"), center("y"));
        let mut group = object("composite", "组合", x, y);
        let key = group["id"].clone();
        group["zIndex"] = json!(
            selected
                .iter()
                .map(|o| n(o, "zIndex", 0.))
                .fold(f32::NEG_INFINITY, f32::max)
        );
        if index.is_some() {
            group["parentId"] = json!(parent);
        }
        let setup = &mut self.scene_mut()["setup"];
        let holder = if let Some(i) = index {
            &mut setup["objects"][i]
        } else {
            &mut *setup
        };
        let mut ordered = arr(holder, "renderChain")
            .iter()
            .filter(|v| ids.iter().any(|id| **v == *id))
            .cloned()
            .collect::<Vec<_>>();
        for id in ids {
            if !ordered.iter().any(|v| v == id) {
                ordered.push(json!(id));
            }
        }
        group["childIds"] = json!(ordered);
        group["renderChain"] = json!(ordered);
        for field in ["childIds", "renderChain"] {
            if index.is_none() && field == "childIds" {
                continue;
            }
            let mut chain = arr(holder, field).to_vec();
            let pos = chain
                .iter()
                .position(|v| ordered.contains(v))
                .unwrap_or(chain.len());
            chain.retain(|v| !ordered.contains(v));
            chain.insert(pos, key.clone());
            holder[field] = json!(chain);
        }
        for o in setup["objects"].as_array_mut().unwrap() {
            if ordered.contains(&o["id"]) {
                o["parentId"] = key.clone();
                o["x"] = json!(n(o, "x", 0.) - x);
                o["y"] = json!(n(o, "y", 0.) - y);
            }
        }
        push(setup, "objects", group);
        self.object = key.as_str().unwrap().to_owned();
        Ok(())
    }
    pub fn ungroup(&mut self, i: usize) -> Result<()> {
        let g = self.objs()[i].clone();
        let parent = st(&g, "parentId");
        let index = self.objs().iter().position(|v| v["id"] == parent);
        ensure!(
            g["type"] == "composite" && (parent.is_empty() || index.is_some()),
            "无效组合"
        );
        ensure!(
            !arr(self.scene(), "script")
                .iter()
                .any(|b| b["instanceId"] == g["id"]),
            "请先更换说话人"
        );
        let setup = &mut self.scene_mut()["setup"];
        let mut keys = vec![];
        for o in setup["objects"].as_array_mut().unwrap() {
            if o["parentId"] == g["id"] {
                let combined = crate::render::Aff::local(&g).mul(crate::render::Aff::local(o));
                combined.apply_to(o);
                o["alpha"] = json!(n(o, "alpha", 1.) * n(&g, "alpha", 1.));
                if g["visible"] == false {
                    o["visible"] = json!(false);
                }
                if index.is_some() {
                    o["parentId"] = json!(parent);
                } else {
                    o.as_object_mut().unwrap().remove("parentId");
                }
                keys.push(o["id"].clone());
            }
        }
        keys.sort_by_key(|id| {
            arr(&g, "renderChain")
                .iter()
                .position(|k| k == id)
                .unwrap_or(usize::MAX)
        });
        let holder = if let Some(i) = index {
            &mut setup["objects"][i]
        } else {
            &mut *setup
        };
        for field in ["childIds", "renderChain"] {
            if field == "childIds" && index.is_none() {
                continue;
            }
            let mut chain = arr(holder, field).to_vec();
            chain.retain(|v| !keys.contains(v));
            let pos = chain
                .iter()
                .position(|v| *v == g["id"])
                .unwrap_or(chain.len());
            chain.splice(pos..pos, keys.clone());
            holder[field] = json!(chain);
        }
        self.remove_object(i)
    }
}
impl Document {
    pub fn save_copy(&mut self, path: &Path) -> Result<()> {
        ensure!(crate::package::native(path), "工程副本仅支持 .aaproj 格式");
        let mut copy = self.p.clone();
        sync_legacy(&mut copy)?;
        crate::package::write(path, &copy, Some(self.root()), false)?;
        let mut next = Self::open(path)?;
        next.select(self.ep, self.sc);
        next.normalize();
        *self = next;
        Ok(())
    }
}

#[test]
fn plugin_copy_remaps_only_object_inputs() {
    let mut q = json!({"type":"aa_plugin","nodes":[{"id":"a","inputs":["a","source","@object:a","@object:b","@post:a"]}]});
    remap(&mut q, &HashMap::from([("a".into(), "copy".into())]));
    assert_eq!(
        q["nodes"][0],
        json!({"id":"a","inputs":["a","source","@object:copy","@object:b","@post:copy"]})
    );
}
