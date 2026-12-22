//! Only edit ordinary exposure spans. Keep instance identities across keys,
//! as AniCraft's F6 does; Arc::make_mut isolates each edited drawing.
use super::*;
use anicraft_doc::{ColorEffect, ColorTransform, Element, Layer, LayerId, LayerKind};
use std::sync::Arc;

const END: u32 = 100_000;

pub(super) fn check_layer(s: &Session, id: u64) -> Result<&Layer> {
    ensure!(
        s.editing.is_empty() || s.editing_symbol().is_some(),
        "仅支持场景或元件时间轴"
    );
    let tl = s.timeline();
    let l = tl.layer(LayerId(id)).context("当前时间轴没有该图层")?;
    ensure!(!l.locked && !tl.locked_by_folder(l.id), "图层已锁定");
    ensure!(
        l.kind == LayerKind::Normal
            && l.parent.is_none()
            && l.armature.is_none()
            && l.rig_parent.is_none()
            && l.depth_keys.is_empty()
            && !tl.layers.iter().any(|other| other.rig_parent == Some(l.id)),
        "仅支持独立普通图层"
    );
    ensure!(
        l.keyframes.iter().all(|k| k.tween.is_none()
            && k.motion.is_none()
            && k.sound.is_none()
            && k.script.is_none()
            && k.hints.is_empty()
            && k.pose.is_empty()
            && k.duration > 0
            && k.end() <= END)
            && l.keyframes.windows(2).all(|p| p[0].end() <= p[1].start),
        "不支持补间、脚本、音频、骨骼或异常关键帧"
    );
    Ok(l)
}

fn element(layer: &mut Layer, frame: u32, id: u64) -> Result<&mut Element> {
    let i = layer
        .keyframe_starting_at(frame)
        .context("需要关键帧起点")?;
    let k = layer.keyframe_mut(i).context("关键帧不存在")?;
    let e = k
        .elements
        .iter_mut()
        .find(|e| e.id.0 == id)
        .context("关键帧中没有该元素")?;
    Ok(Arc::make_mut(e))
}

fn split(layer: &mut Layer, frame: u32, from: Option<u32>) -> Result<()> {
    ensure!(
        layer.keyframe_starting_at(frame).is_none(),
        "目标已有关键帧，不能覆盖"
    );
    let end = layer.end_frame();
    ensure!(frame <= end, "不能跨空白区插入");
    let held = layer.keyframe_at(frame).or_else(|| {
        layer
            .keyframes
            .last()
            .filter(|_| frame == end)
            .map(AsRef::as_ref)
    });
    let duration = if frame == end {
        1
    } else {
        held.context("不支持空白区")?.end() - frame
    };
    let source = match from {
        Some(start) => Some(
            &**layer
                .keyframes
                .get(
                    layer
                        .keyframe_starting_at(start)
                        .context("复制源必须是关键帧起点")?,
                )
                .context("复制源不存在")?,
        ),
        None => held,
    };
    let mut key = anicraft_doc::Keyframe::new(frame, duration);
    if let Some(src) = source {
        key.elements = src.elements.clone();
        key.effects = src.effects.clone();
    }
    let i = layer.keyframes.partition_point(|k| k.start < frame);
    if frame < end {
        let prev = layer
            .keyframe_mut(i.checked_sub(1).context("缺少前一帧")?)
            .context("缺少前一帧")?;
        prev.duration = frame - prev.start;
    }
    layer.keyframes.insert(i, Arc::new(key));
    Ok(())
}

pub(super) fn edit(s: &mut Session, op: &Edit) -> Result<()> {
    use Edit::*;
    let (id, frame) = match *op {
        InsertKey { layer, frame }
        | CopyKey { layer, frame, .. }
        | KeyTransform { layer, frame, .. }
        | KeyColor { layer, frame, .. }
        | KeyDuration { layer, frame, .. } => (layer, frame),
        _ => anyhow::bail!("不支持的关键帧操作"),
    };
    ensure!(frame < END, "帧超出编辑范围");
    check_layer(s, id)?;
    let tl = if let Some(symbol) = s.editing_symbol() {
        let entry = s
            .doc
            .library
            .iter_mut()
            .find(|item| item.id == symbol)
            .context("元件不存在")?;
        &mut Arc::make_mut(entry).timeline
    } else {
        s.doc.timeline_mut(s.scene)
    };
    let l = tl.layer_mut(LayerId(id)).context("图层不存在")?;
    match *op {
        InsertKey { .. } => split(l, frame, None)?,
        CopyKey { from, .. } => split(l, frame, Some(from))?,
        KeyDuration { duration, .. } => {
            let i = l.keyframe_starting_at(frame).context("需要关键帧起点")?;
            let delta = i64::from(duration) - i64::from(l.keyframes[i].duration);
            ensure!(
                duration > 0 && i64::from(l.end_frame()) + delta <= i64::from(END),
                "持续时间越界"
            );
            Arc::make_mut(&mut l.keyframes[i]).duration = duration;
            for key in &mut l.keyframes[i + 1..] {
                let key = Arc::make_mut(key);
                key.start = (i64::from(key.start) + delta) as u32;
            }
        }
        KeyTransform {
            element: id,
            x,
            y,
            sx,
            sy,
            rotation,
            ..
        } => {
            ensure!(
                [x, y, rotation].iter().all(|v| v.abs() <= 1e6)
                    && [sx, sy].iter().all(|v| (0.001..=1000.).contains(&v.abs())),
                "变换超出范围"
            );
            let e = element(l, frame, id)?;
            let mut d = e.transform.decompose();
            d.tx = x;
            d.ty = y;
            d.sx = sx;
            d.sy = sy;
            d.rotation = rotation.to_radians();
            e.transform = d.compose();
        }
        KeyColor {
            element: id,
            mul,
            add,
            ..
        } => {
            ensure!(
                mul.iter().chain(&add).all(|v| v.abs() <= 1.),
                "颜色乘数与偏移必须在 -1..1"
            );
            element(l, frame, id)?.color = ColorEffect::Advanced(ColorTransform { mul, add });
        }
        _ => unreachable!(),
    }
    s.state = anicraft_engine::history::fresh_state();
    s.revision += 1;
    s.drop_caches();
    Ok(())
}

impl Editor {
    /// Detached persistent tree: no changes to playhead, dirty flag, history or selection.
    pub fn detached(&self) -> Self {
        let current = &self.session;
        let mut session = Session::new(Default::default());
        session.doc = current.doc.clone();
        session.editing = current.editing.clone();
        session.scene = current.scene;
        session.frame = current.frame;
        session.layer = current.layer;
        session.selection = current.selection.clone();
        session.layer_sel = current.layer_sel.clone();
        Self {
            session,
            report: self.report.clone(),
            revision: self.revision,
        }
    }
    pub fn key_info(&self, layer: u64) -> Value {
        let s = &self.session;
        let Some(l) = s.timeline().layer(LayerId(layer)) else {
            return Value::Null;
        };
        let reason = check_layer(s, layer).err().map(|e| e.to_string());
        let keys=l.keyframes.iter().map(|k|json!({"start":k.start,"duration":k.duration,"label":k.label,"has_tween":k.tween.is_some()||k.motion.is_some(),
            "elements":k.elements.iter().map(|e|{
                let d=e.transform.decompose();
                json!({"id":e.id.0,"name":e.name,"matrix":e.transform.m,"color":e.color.transform(),"transform":{"x":d.tx,"y":d.ty,"sx":d.sx,"sy":d.sy,"rotation":d.rotation.to_degrees()}})
            }).collect::<Vec<_>>() })).collect::<Vec<_>>();
        json!({"locked":l.locked,"key_editable":reason.is_none(),"restriction":reason,"keyframes":keys})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(dir: &std::path::Path) -> Result<Editor> {
        std::fs::write(
            dir.join("DOMDocument.xml"),
            r##"<DOMDocument xmlns="http://ns.adobe.com/xfl/2008/" width="160" height="90"><timelines><DOMTimeline name="S"><layers><DOMLayer name="A"><frames><DOMFrame index="0" duration="8"><elements><DOMRectangleObject name="box" x="0" y="0" objectWidth="20" objectHeight="20"><matrix><Matrix tx="10" ty="10"/></matrix><fill><SolidColor color="#ff0000"/></fill></DOMRectangleObject></elements></DOMFrame></frames></DOMLayer></layers></DOMTimeline></timelines></DOMDocument>"##,
        )?;
        Editor::open(dir)
    }
    #[test]
    fn key_batch_roundtrip_undo_and_isolation() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut e = fixture(dir.path())?;
        let source = dir.path().join("DOMDocument.xml");
        let original = std::fs::read(&source)?;
        let layer = e.view().timeline().layers[0].id.0;
        let old = e.key_info(layer);
        let element = old["keyframes"][0]["elements"][0]["id"]
            .as_u64()
            .context("missing rectangle")?;
        let ops = [
            Edit::InsertKey { layer, frame: 3 },
            Edit::KeyTransform {
                layer,
                frame: 3,
                element,
                x: 70.,
                y: 10.,
                sx: 1.,
                sy: 1.,
                rotation: 0.,
            },
            Edit::KeyColor {
                layer,
                frame: 3,
                element,
                mul: [0., 0., 0., 1.],
                add: [0., 1., 0., 0.],
            },
            Edit::CopyKey {
                layer,
                from: 0,
                frame: 6,
            },
            Edit::KeyDuration {
                layer,
                frame: 3,
                duration: 5,
            },
        ];
        let mut probe = e.detached();
        probe.apply(0, &ops)?;
        assert_eq!(e.key_info(layer), old);
        assert!(!e.view().is_dirty());
        let before = probe.render()?.rgba;
        probe.frame(3);
        assert_ne!(before, probe.render()?.rgba);
        probe.frame(8);
        assert_eq!(before, probe.render()?.rgba);
        e.apply(0, &ops)?;
        assert!(e.view().is_dirty());
        let updated = e.key_info(layer);
        assert_eq!(updated["keyframes"][2]["start"], 8);
        assert_eq!(
            updated["keyframes"][1]["elements"][0]["color"]["add"][1],
            1.0
        );
        e.history(false)?;
        assert_eq!(old, e.key_info(layer));
        e.history(true)?;
        assert_eq!(updated, e.key_info(layer));
        let dest = dir.path().join("copy.anicraft");
        e.save_copy(&dest)?;
        assert_eq!(Editor::open(&dest)?.key_info(layer), updated);
        assert!(e.save_copy(&dest).is_err());
        assert_eq!(original, std::fs::read(source)?);
        Ok(())
    }
    #[test]
    fn key_restrictions_and_rollback() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut e = fixture(dir.path())?;
        let layer = e.view().timeline().layers[0].id.0;
        let old = e.key_info(layer);
        for bad in [
            Edit::InsertKey { layer, frame: 0 },
            Edit::CopyKey {
                layer,
                from: 1,
                frame: 5,
            },
            Edit::KeyDuration {
                layer,
                frame: 0,
                duration: 0,
            },
            Edit::KeyDuration {
                layer,
                frame: 0,
                duration: u32::MAX,
            },
            Edit::KeyColor {
                layer,
                frame: 0,
                element: 0,
                mul: [2.; 4],
                add: [0.; 4],
            },
        ] {
            assert!(
                e.apply(0, &[Edit::InsertKey { layer, frame: 2 }, bad])
                    .is_err()
            );
            assert_eq!(e.key_info(layer), old);
            assert_eq!(e.revision(), 0);
            assert!(!e.view().in_gesture() && !e.view().is_dirty());
        }
        e.session
            .doc
            .timeline_mut(0)
            .layer_mut(LayerId(layer))
            .unwrap()
            .locked = true;
        assert!(e.apply(0, &[Edit::InsertKey { layer, frame: 3 }]).is_err());
        Ok(())
    }
}
