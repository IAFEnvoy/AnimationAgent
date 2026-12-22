//! One isolated editor per client. Never accept a destination path from a tool.
use super::*;
use aa_animate_core::{Edit, Editor};
use std::path::PathBuf;
pub(crate) fn tools() -> Vec<V> {
    let scope = json!({"document":{"type":"string"},"revision":{"type":"integer","minimum":0},"frame":{"type":"integer","minimum":0}});
    let mut read = scope.clone();
    read["include_frame"] = json!({"type":"boolean","description":"Return frame_image (base64 PNG) for the current source view. Requires matching document, revision and frame. Does not seek or save."});
    read["include_timeline"] = json!({"type":"boolean","description":"Include layer locks and zero-based key spans with duration and tween presence."});
    read["preview_frame"] = json!({"type":"integer","minimum":0,"maximum":99999,"description":"Render this zero-based frame without seeking. Keep frame equal to the live playhead."});
    let mut navigation = scope.clone();
    navigation["enter_symbol"] = json!({"type":"integer","minimum":0});
    navigation["exit_symbol"] = json!({"type":"boolean"});
    navigation["seek"] = json!({"type":"integer","minimum":0});
    let mut edit = scope.clone();
    edit["edits"] = json!({"type":"array","minItems":1,"maxItems":128,"items":{"type":"object","required":["op"],"properties":{"op":{"type":"string","enum":["rename_symbol","rename_layer","visible","key","transform","swap","insert_key","copy_key","key_transform","key_color","key_duration"]}}}});
    read["compare_edits"] = edit["edits"].clone();
    vec![
        tool(
            "read_source",
            "Read the bound source view, symbols and element IDs. Use include_timeline=true for layer locks and key spans. For a PNG of the current frame, pass include_frame=true and the exact document, revision and zero-based frame from a previous snapshot. preview_frame renders any existing frame; compare_edits takes the same batch as apply_source_edits and returns before/after PNGs and changed_pixels without applying it. Both require exact live document/revision/frame. include_timeline returns key_editable, restriction, keyframes, element transforms and RGBA mul/add. Does not seek or save. Desktop HTTP reads the live document; standalone servers read their own source instance.",
            read,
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
            "Atomic in-memory edits. Each item has op and fields: rename_symbol(symbol,name), rename_layer(layer,name), visible(layer,on), key(layer,frame,insert), transform(element,x,y,sx,sy,rotation), swap(element,symbol). Use read_source(include_timeline=true). On key_editable layers: insert_key(layer,frame) splits a hold or appends one frame; copy_key(layer,from,frame) copies artwork from an exact key start on the same layer. Neither overwrites a key. key_transform(layer,frame,element,x,y,sx,sy,rotation) uses local pixels, signed scales and degrees; key_color(layer,frame,element,mul,add) uses two RGBA arrays of four numbers each in [-1,1]; key_duration(layer,frame,duration) shifts later keys on this layer by the duration delta. Require exact key starts, zero-based frames <100000, positive integer durations. Operations run in order. Does not save.",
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
    let render_frame = name == "read_source" && super::feedback::wants_image(args)?;
    let preview = name == "read_source"
        && (args.get("preview_frame").is_some() || args.get("compare_edits").is_some());
    let timeline = name == "read_source"
        && args.get("include_timeline").map_or(Ok(false), |v| {
            v.as_bool().context("include_timeline 必须是布尔值")
        })?;
    if name != "read_source"
        || preview
        || render_frame
        || ["document", "revision", "frame"]
            .iter()
            .any(|&k| args.get(k).is_some())
    {
        ensure!(
            args["document"] == id
                && args["revision"] == editor.revision()
                && args["frame"] == editor.view().frame,
            "素材、帧或版本不匹配"
        );
    }
    match name {
        "read_source" if preview => return compare(editor, id, args, timeline),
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
            let edits = parse_edits(&args["edits"])?;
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
    let mut data = describe(editor, id, timeline);
    if render_frame {
        data["frame_image"] = png(&editor.render()?)?;
    }
    Ok(data)
}

fn describe(editor: &Editor, id: &str, timeline: bool) -> V {
    let mut data = editor.snapshot();
    data["document"] = json!(id);
    data["editing_symbol"] = json!(editor.view().editing_symbol().map(|s| s.0));
    if timeline && let Some(layers) = data["layers"].as_array_mut() {
        for (item, layer) in layers.iter_mut().zip(&editor.view().timeline().layers) {
            if let V::Object(info) = editor.key_info(layer.id.0) {
                item.as_object_mut().unwrap().extend(info);
            }
        }
    }
    data
}

fn parse_edits(value: &V) -> Result<Vec<Edit>> {
    ensure!(
        value
            .as_array()
            .is_some_and(|a| (1..=128).contains(&a.len())),
        "需要 1 至 128 个操作"
    );
    Ok(serde_json::from_value(value.clone())?)
}

fn png(pic: &aa_animate_core::FrameImage) -> Result<V> {
    super::feedback::png(pic.width, pic.height, &pic.rgba)
}

fn compare(editor: &Editor, id: &str, args: &V, timeline: bool) -> Result<V> {
    let target = args
        .get("preview_frame")
        .unwrap_or(&args["frame"])
        .as_u64()
        .context("需要整数目标帧")?;
    ensure!(
        target < 100_000 && target < u64::from(editor.view().frame_count()),
        "预览帧越界"
    );
    let edits = args.get("compare_edits").map(parse_edits).transpose()?;
    let mut scratch = editor.detached();
    scratch.frame(target as u32);
    let before = scratch.render()?;
    let mut data = json!({"document":id,"revision":editor.revision(),"frame":editor.view().frame,"preview_frame":target,"preview":describe(&scratch,id,timeline),"frame_image":png(&before)?});
    if let Some(edits) = edits {
        // Legacy element operations use the live playhead, not the camera used for preview.
        scratch.frame(editor.view().frame);
        scratch.apply(editor.revision(), &edits)?;
        ensure!(
            target < u64::from(scratch.view().frame_count()),
            "编辑后预览帧越界"
        );
        scratch.frame(target as u32);
        let after = scratch.render()?;
        ensure!(
            (before.width, before.height) == (after.width, after.height),
            "对比画面尺寸不同"
        );
        data["changed_pixels"] = json!(
            before
                .rgba
                .chunks_exact(4)
                .zip(after.rgba.chunks_exact(4))
                .filter(|(a, b)| a != b)
                .count()
        );
        data["after_image"] = png(&after)?;
        data["after_preview"] = describe(&scratch, id, timeline);
        data["applied"] = json!(false);
    }
    Ok(data)
}
