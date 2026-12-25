//! Non-destructive Animate editing. No caller-provided engine command names or file writes.
mod keys;
mod lips;
pub mod xfl;
use anicraft_engine::Session;
use anyhow::{Context, Result, ensure};
pub use lips::lip_keys;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{io::Write, path::Path};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Edit {
    RenameSymbol {
        symbol: u64,
        name: String,
    },
    RenameLayer {
        layer: u64,
        name: String,
    },
    Visible {
        layer: u64,
        on: bool,
    },
    Key {
        layer: u64,
        frame: u32,
        insert: bool,
    },
    InsertKey {
        layer: u64,
        frame: u32,
    },
    CopyKey {
        layer: u64,
        from: u32,
        frame: u32,
    },
    KeyTransform {
        layer: u64,
        frame: u32,
        element: u64,
        x: f32,
        y: f32,
        sx: f32,
        sy: f32,
        rotation: f32,
    },
    KeyColor {
        layer: u64,
        frame: u32,
        element: u64,
        mul: [f32; 4],
        add: [f32; 4],
    },
    KeyDuration {
        layer: u64,
        frame: u32,
        duration: u32,
    },
    Transform {
        element: u64,
        x: f32,
        y: f32,
        sx: f32,
        sy: f32,
        rotation: f32,
    },
    Swap {
        element: u64,
        symbol: u64,
    },
}
#[derive(Serialize)]
pub struct FrameImage {
    pub width: u32,
    pub height: u32,
    #[serde(skip)]
    pub rgba: Vec<u8>,
}
pub struct Editor {
    session: Session,
    pub report: String,
    revision: u64,
}
impl Editor {
    pub fn open(path: &Path) -> Result<Self> {
        ensure!(
            anicraft_engine::is_animate(path)
                || path
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("anicraft")),
            "请选择 FLA、XFL 工程或 .anicraft 副本"
        );
        let mut session = Session::new(Default::default());
        let info = session.execute(
            "file.open",
            &json!({"path":path.to_str().context("路径无法编码")?}),
        )?;
        let report = info["report"]
            .as_str()
            .unwrap_or("已打开 AniCraft 副本")
            .to_owned();
        session.mark_saved();
        Ok(Self {
            session,
            report,
            revision: 0,
        })
    }
    pub fn view(&self) -> &Session {
        &self.session
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn frame(&mut self, f: u32) {
        self.session
            .set_frame(f.min(self.session.frame_count().saturating_sub(1)));
    }
    pub fn enter(&mut self, id: u64) -> Result<()> {
        self.session.execute("symbol.edit", &json!({"symbol":id}))?;
        self.revision += 1;
        Ok(())
    }
    pub fn exit(&mut self) -> Result<()> {
        self.session.execute("symbol.exit", &json!({}))?;
        self.revision += 1;
        Ok(())
    }
    pub fn history(&mut self, redo: bool) -> Result<()> {
        if redo {
            self.session.redo()?;
        } else {
            self.session.undo()?;
        }
        self.revision += 1;
        Ok(())
    }
    fn apply_one(&mut self, op: &Edit) -> Result<()> {
        use Edit::*;
        let s = &mut self.session;
        let (cmd, args) = match op {
            InsertKey { .. }
            | CopyKey { .. }
            | KeyTransform { .. }
            | KeyColor { .. }
            | KeyDuration { .. } => return keys::edit(s, op),
            RenameSymbol { symbol, name } => {
                ("library.rename", json!({"symbol":symbol,"name":name}))
            }
            RenameLayer { layer, name } => ("layer.rename", json!({"layer":layer,"name":name})),
            Visible { layer, on } => ("layer.toggle_visible", json!({"layer":layer,"on":on})),
            Key {
                layer,
                frame,
                insert,
            } => {
                keys::check_layer(s, *layer)?;
                ensure!(*frame < 100000, "帧超出编辑范围");
                if *insert {
                    return keys::edit(
                        s,
                        &InsertKey {
                            layer: *layer,
                            frame: *frame,
                        },
                    );
                }
                ensure!(
                    s.timeline()
                        .layer(anicraft_doc::LayerId(*layer))
                        .and_then(|l| l.keyframe_starting_at(*frame))
                        .is_some(),
                    "需要关键帧起点"
                );
                (
                    "timeline.clear_keyframe",
                    json!({"layer":layer,"frame":frame}),
                )
            }
            Transform {
                element,
                x,
                y,
                sx,
                sy,
                rotation,
            } => {
                ensure!(
                    [x, y, sx, sy, rotation]
                        .into_iter()
                        .all(|v| v.is_finite() && v.abs() <= 1e6),
                    "无效变换"
                );
                s.execute("element.select", &json!({"ids":[element]}))?;
                ensure!(s.selection.id_list() == [*element], "元素不可编辑");
                (
                    "element.set_transform",
                    json!({"x":x,"y":y,"sx":sx,"sy":sy,"rotation":rotation}),
                )
            }
            Swap { element, symbol } => {
                s.execute("element.select", &json!({"ids":[element]}))?;
                ensure!(s.selection.id_list() == [*element], "元素不可编辑");
                ("element.swap_symbol", json!({"symbol":symbol}))
            }
        };
        s.execute(cmd, &args)?;
        Ok(())
    }
    pub fn apply(&mut self, revision: u64, edits: &[Edit]) -> Result<()> {
        ensure!(revision == self.revision, "编辑版本已变化，请刷新后重试");
        ensure!((1..=128).contains(&edits.len()), "需要 1 至 128 个操作");
        self.session.begin_gesture("编辑素材副本");
        for edit in edits {
            if let Err(e) = self.apply_one(edit) {
                self.session.revert_gesture();
                self.session.end_gesture();
                self.session.drop_caches();
                return Err(e);
            }
        }
        self.session.end_gesture();
        self.frame(self.session.frame);
        self.revision += 1;
        Ok(())
    }
    pub fn render(&self) -> Result<FrameImage> {
        let pic = self.session.stage_picture();
        let stage = &pic.doc.stage;
        let scale = (1280. / (stage.width.max(1) as f32))
            .min(900. / (stage.height.max(1) as f32))
            .min(1.);
        let pix = anicraft_render::render_frame(&pic.doc, pic.frame, scale)?;
        Ok(FrameImage {
            width: pix.width,
            height: pix.height,
            rgba: pix.to_rgba8(),
        })
    }
    pub fn save_copy(&mut self, path: &Path) -> Result<()> {
        ensure!(
            path.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("anicraft")),
            "只能新建 .anicraft 副本"
        );
        let mut temp = tempfile::NamedTempFile::new_in(
            path.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
        )?;
        let data = anicraft_engine::format::to_json(&self.session.doc)?;
        anicraft_engine::format::from_json(&data)?;
        temp.write_all(data.as_bytes())?;
        temp.flush()?;
        temp.as_file().sync_all()?;
        temp.persist_noclobber(path)
            .context("无法保存，请使用新文件名")?;
        self.session.mark_saved();
        Ok(())
    }
    pub fn snapshot(&self) -> Value {
        let s = &self.session;
        json!({"revision":self.revision,"report":self.report,"frame":s.frame,"frames":s.frame_count(),"symbols":s.doc.library.iter().map(|v|json!({"id":v.id.0,"name":v.name})).collect::<Vec<_>>(),"layers":s.timeline().layers.iter().map(|l|json!({"id":l.id.0,"name":l.name,"visible":l.visible,"elements":l.keyframe_at(s.frame).into_iter().flat_map(|k|&k.elements).map(|v|json!({"id":v.id.0,"name":v.name,"matrix":v.transform.m})).collect::<Vec<_>>()})).collect::<Vec<_>>()})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn roundtrip(path: &Path) -> Result<()> {
        let mut editor = Editor::open(path)?;
        let frame = editor.render()?;
        assert_eq!(
            frame.rgba.len(),
            frame.width as usize * frame.height as usize * 4
        );
        let dir = tempfile::tempdir()?;
        let copy = dir.path().join("copy.anicraft");
        let layer = editor
            .view()
            .timeline()
            .layers
            .first()
            .context("missing layer")?
            .id
            .0;
        editor.apply(
            0,
            &[Edit::RenameLayer {
                layer,
                name: "测试图层".into(),
            }],
        )?;
        editor.save_copy(&copy)?;
        let saved = Editor::open(&copy)?;
        assert_eq!(saved.view().timeline().layers[0].name, "测试图层");
        assert_eq!(
            saved.view().doc.library.len(),
            editor.view().doc.library.len()
        );
        Ok(())
    }
    #[test]
    fn xfl_directory_and_marker() -> Result<()> {
        let dir = tempfile::tempdir()?;
        std::fs::write(
            dir.path().join("DOMDocument.xml"),
            r#"<DOMDocument xmlns="http://ns.adobe.com/xfl/2008/" width="320" height="180"><timelines><DOMTimeline name="Scene"><layers><DOMLayer name="A"><frames><DOMFrame index="0"><elements/></DOMFrame></frames></DOMLayer></layers></DOMTimeline></timelines></DOMDocument>"#,
        )?;
        let marker = dir.path().join("test.xfl");
        std::fs::write(&marker, "PROXY-CS5")?;
        roundtrip(dir.path())?;
        roundtrip(&marker)
    }
    #[test]
    #[ignore = "requires AA_SOURCE_FIXTURES"]
    fn local_sources() -> Result<()> {
        for path in std::env::split_paths(&std::env::var_os("AA_SOURCE_FIXTURES").unwrap()) {
            eprintln!("{}", path.display());
            roundtrip(&path)?;
        }
        Ok(())
    }
    #[test]
    fn atomic_history_no_clobber() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let input = dir.path().join("initial.anicraft");
        anicraft_engine::format::save(&Default::default(), &input)?;
        let mut e = Editor::open(&input)?;
        let layer = e.view().timeline().layers[0].id.0;
        let rename = Edit::RenameLayer {
            layer,
            name: "改名".into(),
        };
        let before = e.snapshot();
        assert!(
            e.apply(
                0,
                &[
                    rename.clone(),
                    Edit::RenameLayer {
                        layer: u64::MAX,
                        name: "错误".into()
                    }
                ]
            )
            .is_err()
        );
        assert_eq!(before, e.snapshot());
        e.apply(0, &[rename.clone(), Edit::Visible { layer, on: false }])?;
        assert!(!e.view().timeline().layers[0].visible);
        assert!(e.apply(0, &[rename]).is_err());
        e.history(false)?;
        assert_eq!(before["layers"], e.snapshot()["layers"]);
        e.history(true)?;
        assert!(e.save_copy(&input).is_err());
        assert!(e.save_copy(&dir.path().join("bad.fla")).is_err());
        let dest = dir.path().join("copy.anicraft");
        e.save_copy(&dest)?;
        assert_eq!(
            Editor::open(&dest)?.snapshot()["layers"],
            e.snapshot()["layers"]
        );
        Ok(())
    }
}

impl Editor {
    pub fn hit(&self, x: f32, y: f32) -> Option<(u64, u64)> {
        let s = &self.session;
        let pt =
            anicraft_geom::Vec2::new(x * s.doc.stage.width as f32, y * s.doc.stage.height as f32);
        let pt = if let Some(v) = s.edit_view() {
            anicraft_geom::Vec2::new((pt.x - v.origin.x) / v.scale, (pt.y - v.origin.y) / v.scale)
        } else {
            pt
        };
        s.hit_test(pt, 3.).map(|(l, e)| (l.0, e.0))
    }
    pub fn enter_instance(&mut self, id: u64) -> Result<()> {
        self.session.execute("symbol.edit", &json!({"id":id}))?;
        self.revision += 1;
        Ok(())
    }
}
