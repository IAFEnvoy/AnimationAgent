use super::*;

#[derive(Clone)]
pub(in crate::desktop) struct LibraryDrag {
    pub(super) row: V,
    pub(super) source: PathBuf,
}

pub(super) struct DropPoint {
    pub(super) source: PathBuf,
    scene: (usize, usize),
    world: [f32; 2],
}
impl Studio {
    pub(in crate::desktop) fn drop_library(
        &mut self,
        drag: &LibraryDrag,
        uv: e::Vec2,
    ) -> Result<()> {
        ensure!(
            self.edit.record.is_none() && self.path_editor.is_none(),
            "请结束录制或路径编辑后再插入素材"
        );
        ensure!(
            catalog::location()? == drag.source,
            "素材库已切换，请重新拖放"
        );
        let m = Store::current()?.get(
            st(&drag.row, "id"),
            drag.row["version"].as_i64().context("无效素材版本")?,
        )?;
        ensure!(self.personal.job.is_none(), "素材库正忙，请稍后重试");
        self.stop();
        let frame = crate::timeline::evaluate(
            self.doc.root(),
            &self.doc.p,
            self.doc.scene(),
            self.time,
            self.setup,
        );
        let point = DropPoint {
            source: drag.source.clone(),
            scene: (self.doc.ep, self.doc.sc),
            world: crate::render::Aff::camera(&frame.camera)
                .inv()
                .xy(uv.x, uv.y),
        };
        self.apply_personal(&drag.row, m, true, None, Some(point))
    }
}
impl DropPoint {
    pub(super) fn validate(&self, doc: &Document) -> Result<()> {
        ensure!(self.scene == (doc.ep, doc.sc), "场景已切换，请重新拖放");
        ensure!(
            catalog::location()? == self.source,
            "素材库已切换，请重新拖放"
        );
        Ok(())
    }
    pub(super) fn position(self, doc: &mut Document, before: usize) -> Result<()> {
        let selected = doc.object.clone();
        let added = doc.scene_mut()["setup"]["objects"]
            .as_array_mut()
            .and_then(|v| v.get_mut(before..))
            .context("未找到新增图层")?;
        translate(added, &selected, self.world)
    }
}
fn translate(added: &mut [V], selected: &str, world: [f32; 2]) -> Result<()> {
    let anchor = added
        .iter()
        .find(|o| o["id"] == selected && st(o, "parentId").is_empty())
        .context("素材没有新增可定位的根图层")?;
    let dx = world[0] - n(anchor, "x", 0.);
    let dy = world[1] - n(anchor, "y", 0.);
    ensure!(dx.is_finite() && dy.is_finite(), "落点坐标无效");
    for o in added.iter_mut().filter(|o| st(o, "parentId").is_empty()) {
        o["x"] = json!(n(o, "x", 0.) + dx);
        o["y"] = json!(n(o, "y", 0.) + dy);
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drop_respects_zoom_and_group_offsets() -> Result<()> {
        let at =
            crate::render::Aff::camera(&json!({"x":100,"y":200,"width":800,"height":400,"zoom":2}))
                .inv()
                .xy(0.75, 0.25);
        let mut added = [
            json!({"id":"a","x":30,"y":10}),
            json!({"id":"b","x":40,"y":20}),
            json!({"id":"c","parentId":"a","x":7}),
        ];
        translate(&mut added, "a", at)?;
        assert!((n(&added[0], "x", 0.) - 200.).abs() < 0.001);
        assert!((n(&added[1], "y", 0.) - 160.).abs() < 0.001);
        assert_eq!(added[2]["x"], 7);
        assert!(translate(&mut added, "old", at).is_err());
        Ok(())
    }
}
