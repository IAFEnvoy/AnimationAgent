use super::{commands::Command, *};
use Command::*;

// Clipboard templates are project-local. Detach only the snapshot, retaining world coordinates.
fn snapshot(doc: &Document, i: usize) -> Result<V> {
    let mut root = doc.objs()[i].clone();
    if !st(&root, "parentId").is_empty() {
        world_transform(doc.objs(), i).apply_to(&mut root);
        root.as_object_mut().unwrap().remove("parentId");
    }
    let id = root["id"].clone();
    let mut objects = vec![root];
    objects.extend(
        doc.objs()
            .iter()
            .filter(|o| o["id"] != id && within(doc.objs(), o, id.as_str().unwrap_or_default()))
            .cloned(),
    );
    Ok(json!({"objects":objects,"renderChain":[id]}))
}

fn reorder(doc: &mut Document, index: usize, command: Command) {
    let objects = doc.objs();
    let parent = st(&objects[index], "parentId");
    let holder = objects
        .iter()
        .find(|o| !parent.is_empty() && o["id"] == parent)
        .unwrap_or(&doc.scene()["setup"]);
    let chain = arr(holder, "renderChain");
    let mut order: Vec<_> = (0..objects.len())
        .filter(|&j| st(&objects[j], "parentId") == parent)
        .collect();
    let z = |j: usize| n(&objects[j], "zIndex", 0.);
    order.sort_by_cached_key(|&j| {
        chain
            .iter()
            .position(|v| *v == objects[j]["id"])
            .unwrap_or(usize::MAX)
    });
    order.sort_by(|&a, &b| z(a).total_cmp(&z(b)));
    let at = order.iter().position(|&j| j == index).unwrap();
    let last = order.len() - 1;
    let to = match command {
        Front => last,
        Forward => (at + 1).min(last),
        Backward => at.saturating_sub(1),
        Back => 0,
        _ => unreachable!(),
    };
    if at == to {
        return;
    }
    // zIndex is authoritative. Resolve ties in renderChain order before moving.
    let mut levels: Vec<_> = order.iter().copied().map(z).collect();
    for j in 1..levels.len() {
        if levels[j] <= levels[j - 1] {
            levels[j] = levels[j - 1] + 1.;
        }
    }
    order.remove(at);
    order.insert(to, index);
    let objects = &mut doc.scene_mut()["setup"]["objects"];
    for (j, level) in order.into_iter().zip(levels) {
        if n(&objects[j], "zIndex", 0.) != level {
            objects[j]["zIndex"] = json!(level);
        }
    }
}

impl Studio {
    pub(super) fn edit_command(&mut self, cmd: Command) -> Result<()> {
        match cmd {
            All | Invert | NoneSelected => {
                self.group = self
                    .doc
                    .objs()
                    .iter()
                    .filter(|o| {
                        cmd != NoneSelected
                            && st(o, "parentId").is_empty()
                            && (cmd == All || !self.group.contains(st(o, "id")))
                    })
                    .map(|o| st(o, "id").to_owned())
                    .collect();
                self.status = format!(
                    "已勾选 {} 个顶层对象（用于编组、对齐与分布）",
                    self.group.len()
                );
                return Ok(());
            }
            Copy | Cut => {
                let i = self.doc.selected().context("请先选择对象")?;
                let template = snapshot(&self.doc, i)?;
                if cmd == Cut {
                    self.doc.remove_object(i)?;
                    self.group.clear();
                    self.stop();
                    self.path_editor = None;
                }
                self.clipboard = Some(template);
                self.status = "已复制到工程内剪贴板".into();
                return Ok(());
            }
            _ => {}
        }
        self.stop();
        self.setup = true;
        self.path_editor = None;
        match cmd {
            NewEpisode | NewScene | CloneScene => {
                if cmd == NewEpisode {
                    let idx = arr(&self.doc.p, "episodes").len();
                    push(&mut self.doc.p, "episodes", episode(&uid(), idx + 1));
                    self.doc.select(idx, 0);
                }
                self.doc.add_scene(cmd == CloneScene);
                self.reset();
            }
            Paste | PasteHere => {
                let mut t = self.clipboard.clone().context("工程内剪贴板为空")?;
                if cmd == Paste {
                    let root = &mut t["objects"][0];
                    root["x"] = json!(n(root, "x", 0.) + 48.);
                }
                self.doc.instantiate(&t);
            }
            ShowAll => {
                for o in self.doc.scene_mut()["setup"]["objects"]
                    .as_array_mut()
                    .unwrap()
                {
                    if o["visible"] == false {
                        o["visible"] = json!(true);
                    }
                }
            }
            _ => {
                let i = self.doc.selected().context("请先选择对象")?;
                let o = &mut self.doc.scene_mut()["setup"]["objects"][i];
                match cmd {
                    Duplicate => self.doc.duplicate(i),
                    Remove => {
                        self.doc.remove_object(i)?;
                        self.group.clear();
                    }
                    Detach => self.doc.reparent(i, "")?,
                    Front | Back | Forward | Backward => reorder(&mut self.doc, i, cmd),
                    Visibility => o["visible"] = json!(o["visible"] == false),
                    FlipH => o["flipX"] = json!(o["flipX"] != true),
                    FlipV => {
                        o["scaleY"] = json!(-n(o, "scaleY", 1.));
                        o["aaShearX"] = json!(-n(o, "aaShearX", 0.));
                    }
                    Clockwise | CounterClockwise | HalfTurn => {
                        let turns = match cmd {
                            Clockwise => 1.,
                            CounterClockwise => -1.,
                            _ => 2.,
                        };
                        o["rotation"] =
                            json!(n(o, "rotation", 0.) + std::f32::consts::FRAC_PI_2 * turns);
                    }
                    ResetTransform => {
                        for k in ["scaleX", "scaleY"] {
                            o[k] = json!(1.);
                        }
                        o["flipX"] = json!(false);
                        o["rotation"] = json!(0.);
                        o["aaShearX"] = json!(0.);
                    }
                    _ => unreachable!(),
                }
            }
        }
        self.render_key.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn scene() -> Studio {
        let mut app = Studio::default();
        app.doc.p = json!({"episodes":[{"scenes":[{"setup":{"renderChain":["b","a","g"],"objects":[{"id":"a"},{"id":"b"},{"id":"g","type":"composite","x":100,"childIds":["child"],"renderChain":["child"]},{"id":"child","x":20,"parentId":"g"}]}}]}]});
        app.doc.object = "g".into();
        app
    }
    #[test]
    fn clipboard_is_a_snapshot_with_fresh_links() -> Result<()> {
        let mut app = scene();
        Copy.run(&mut app)?;
        NewScene.run(&mut app)?;
        PasteHere.run(&mut app)?;
        let o = app.doc.objs();
        assert_eq!(o.len(), 2);
        assert_ne!(o[0]["id"], "g");
        assert_eq!(o[1]["parentId"], o[0]["id"]);
        assert_eq!(o[0]["childIds"][0], o[1]["id"]);
        assert_eq!(o[0]["x"], 100);
        app.install_document(Document::default());
        assert!(app.clipboard.is_none());
        Ok(())
    }
    #[test]
    fn child_copy_and_cut_guard() -> Result<()> {
        let mut app = scene();
        assert!(Cut.run(&mut app).is_err());
        assert!(app.clipboard.is_none());
        app.doc.object = "child".into();
        Copy.run(&mut app)?;
        PasteHere.run(&mut app)?;
        assert_eq!(n(&app.doc.objs()[4], "x", 0.), 120.);
        assert_eq!(app.doc.objs()[3]["parentId"], "g");
        Ok(())
    }
    #[test]
    fn stacking_respects_chain_and_excludes_children() -> Result<()> {
        let mut app = scene();
        Backward.run(&mut app)?;
        let o = app.doc.objs();
        assert!(n(&o[1], "zIndex", 0.) < n(&o[2], "zIndex", 0.));
        assert!(n(&o[2], "zIndex", 0.) < n(&o[0], "zIndex", 0.));
        assert!(o[3]["zIndex"].is_null());
        All.run(&mut app)?;
        assert_eq!(app.group.len(), 3);
        Invert.run(&mut app)?;
        assert!(app.group.is_empty());
        Ok(())
    }
    #[test]
    fn transform_reset_preserves_position() -> Result<()> {
        let mut app = scene();
        Clockwise.run(&mut app)?;
        FlipV.run(&mut app)?;
        assert_eq!(n(&app.doc.objs()[2], "scaleY", 0.), -1.);
        ResetTransform.run(&mut app)?;
        let o = &app.doc.objs()[2];
        assert_eq!(n(o, "rotation", 1.), 0.);
        assert_eq!(n(o, "x", 0.), 100.);
        Ok(())
    }
}
