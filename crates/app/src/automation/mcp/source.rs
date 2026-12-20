//! One isolated editor per client. Never accept a destination path from a tool.
use super::*;
use aa_animate_core::{Edit, Editor};
use std::path::PathBuf;
pub(crate) fn tools() -> Vec<V> {
    let scope = json!({"document":{"type":"string"},"revision":{"type":"integer","minimum":0},"frame":{"type":"integer","minimum":0}});
    let mut navigation = scope.clone();
    navigation["enter_symbol"] = json!({"type":"integer","minimum":0});
    navigation["exit_symbol"] = json!({"type":"boolean"});
    navigation["seek"] = json!({"type":"integer","minimum":0});
    let mut edit = scope.clone();
    edit["edits"] = json!({"type":"array","minItems":1,"maxItems":128,"items":{"type":"object","required":["op"],"properties":{"op":{"type":"string","enum":["rename_symbol","rename_layer","visible","key","transform","swap"]}}}});
    vec![
        tool(
            "read_source",
            "Read the isolated source session, layers, symbols, element IDs and zero-based frame. Not the desktop's unsaved changes.",
            json!({}),
            &[],
        ),
        tool(
            "navigate_source",
            "Change the current view. Supply exactly one: enter_symbol (library ID), exit_symbol (true), or seek (zero-based frame). Returns an updated snapshot.",
            navigation,
            &["document", "revision", "frame"],
        ),
        tool(
            "apply_source_edits",
            "Atomic in-memory edits. Each item has op and fields: rename_symbol(symbol,name), rename_layer(layer,name), visible(layer,on), key(layer,frame,insert), transform(element,x,y,sx,sy,rotation), swap(element,symbol). Use IDs from read_source. Does not save.",
            edit,
            &["document", "revision", "frame", "edits"],
        ),
        tool(
            "save_source_copy",
            "Only on explicit user request: create a new .anicraft sibling. Never overwrites the input or an existing file.",
            scope,
            &["document", "revision", "frame"],
        ),
    ]
}
pub(super) struct Session {
    editor: Editor,
    id: String,
    path: PathBuf,
}
impl Session {
    pub(super) fn open(path: &Path) -> Result<Self> {
        Ok(Self {
            editor: Editor::open(path)?,
            id: uid(),
            path: path.canonicalize()?,
        })
    }
    pub(super) fn call(&mut self, name: &str, args: &V) -> Result<V> {
        execute(&mut self.editor, &self.id, &self.path, name, args)
    }
}
pub(crate) fn execute(
    editor: &mut Editor,
    id: &str,
    path: &Path,
    name: &str,
    args: &V,
) -> Result<V> {
    if name != "read_source" {
        ensure!(
            args["document"] == id
                && args["revision"] == editor.revision()
                && args["frame"] == editor.view().frame,
            "素材、帧或版本不匹配"
        );
    }
    match name {
        "read_source" => {}
        "navigate_source" => {
            ensure!(
                args.as_object().is_some_and(|a| a.len() == 4),
                "请选择一个定位操作"
            );
            if let Some(id) = args["enter_symbol"].as_u64() {
                ensure!(editor.view().editing.len() < 64, "已达到元件嵌套上限");
                editor.enter(id)?;
            } else if args["exit_symbol"] == true {
                ensure!(!editor.view().editing.is_empty(), "已在主场景");
                editor.exit()?;
            } else {
                let frame = args["seek"].as_u64().context("需要目标帧")?;
                ensure!(frame < u64::from(editor.view().frame_count()), "目标帧越界");
                editor.frame(frame as u32);
            }
        }
        "apply_source_edits" => {
            let edits: Vec<Edit> = serde_json::from_value(args["edits"].clone())?;
            editor.apply(editor.revision(), &edits)?;
        }
        "save_source_copy" => {
            let path = path.with_file_name(format!(
                "{}-{}.anicraft",
                path.file_stem().context("缺少文件名")?.to_string_lossy(),
                uid()
            ));
            editor.save_copy(&path)?;
            return Ok(json!({"copy":path}));
        }
        _ => bail!("Unknown tool"),
    }
    let mut data = editor.snapshot();
    data["document"] = json!(id);
    data["editing_symbol"] = json!(editor.view().editing_symbol().map(|s| s.0));
    Ok(data)
}
