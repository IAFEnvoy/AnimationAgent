use super::*;
use crate::{
    render::Aff,
    timeline::{self, n, st},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{ImageEncoder, Rgba, RgbaImage, codecs::png::PngEncoder};

mod composite;

pub(super) fn frame_spec() -> V {
    composite::spec(false)
}

pub(super) fn contact_sheet_spec() -> V {
    composite::spec(true)
}

pub(super) fn self_check_spec() -> V {
    let mut spec = contact_sheet_spec();
    spec["name"] = json!("render_self_check");
    spec["description"] = json!(
        "Render 1–8 real composite samples. Return per-frame pixel checks for transparent, flat or repeated images, not PNG data. Warnings are heuristic, not a final export verdict. Use distinct times_ms in scene milliseconds."
    );
    spec
}

pub(super) fn render(project: &V, root: &Path, name: &str, args: &V) -> Result<V> {
    composite::render(project, root, name, args)
}

pub(super) fn spec() -> V {
    tool(
        "preview_scene",
        "Read a revision-bound layout from this scene only. Use mode setup (time_ms=0) or performance and a scene-relative time in milliseconds. Returns camera, subtitle, and visible object bounds (normalized camera coordinates); include_frame=true adds a PNG layout diagram, not a final composite. Does not load linked assets or seek the desktop playhead.",
        json!({"scene":{"type":"string"},"revision":{"type":"string"},"mode":{"type":"string","enum":["setup","performance"]},"time_ms":{"type":"number","minimum":0},"include_frame":{"type":"boolean"}}),
        &["scene", "revision", "mode", "time_ms"],
    )
}

pub(super) fn wants_image(args: &V) -> Result<bool> {
    args.get("include_frame").map_or(Ok(false), |v| {
        v.as_bool().context("include_frame 必须是布尔值")
    })
}

pub(super) fn png(width: u32, height: u32, rgba: &[u8]) -> Result<V> {
    ensure!(
        width > 0
            && height > 0
            && width <= 1280
            && height <= 900
            && rgba.len() == width as usize * height as usize * 4,
        "画面尺寸无效"
    );
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes).write_image(
        rgba,
        width,
        height,
        image::ExtendedColorType::Rgba8,
    )?;
    Ok(
        json!({"mimeType":"image/png","encoding":"base64","width":width,"height":height,"data":STANDARD.encode(bytes)}),
    )
}

pub(super) fn scene(s: &V, args: &V) -> Result<V> {
    super::check_revision(s, args)?;
    let setup = match args["mode"].as_str() {
        Some("setup") => true,
        Some("performance") => false,
        _ => bail!("需要 setup 或 performance 模式"),
    };
    let time = args["time_ms"].as_f64().context("需要 time_ms")?;
    let end = if setup { 0. } else { timeline::length(s) };
    ensure!(
        time >= 0. && time <= f64::from(end) && (time as f32).is_finite(),
        "场景时间越界"
    );
    let diagram = wants_image(args)?;
    // Do not resolve project assets, speech files, or installed plugins from a scene-only endpoint.
    let mut local = s.clone();
    if let Some(blocks) = local.get_mut("script").and_then(V::as_array_mut) {
        for block in blocks {
            if let Some(tts) = block.get_mut("ttsConfig").and_then(V::as_object_mut) {
                tts.remove("audioPath");
            }
        }
    }
    let frame = timeline::evaluate_with(
        Path::new(""),
        &V::Null,
        &local,
        time as f32,
        setup,
        &crate::effects::Registry::default(),
    );
    let cam = Aff::camera(&frame.camera);
    let mut objects = Vec::new();
    let mut image = diagram.then(|| {
        let ratio = (n(&frame.camera, "width", 1456.).max(1.)
            / n(&frame.camera, "height", 819.).max(1.))
        .clamp(1. / 16., 16.);
        let w = (480. * ratio.min(1.)).round() as u32;
        let h = (480. / ratio.max(1.)).round() as u32;
        RgbaImage::from_pixel(w, h, Rgba([24, 30, 40, 255]))
    });
    let by_id: std::collections::HashMap<_, _> =
        frame.objects.iter().map(|o| (st(o, "id"), o)).collect();
    for (i, o) in frame.objects.iter().enumerate() {
        if matches!(
            st(o, "type"),
            "audio" | "camera" | "light" | "mask" | "group" | "screen_effect"
        ) {
            continue;
        }
        let mut alpha = n(o, "alpha", 1.);
        let mut current = o;
        for _ in 0..frame.objects.len() {
            if current["visible"] == false || current["spawned"] == false {
                alpha = 0.;
                break;
            }
            let Some(parent) = by_id.get(st(current, "parentId")) else {
                break;
            };
            alpha *= n(parent, "alpha", 1.);
            current = parent;
        }
        if alpha <= 0. {
            continue;
        }
        let transform = cam.mul(timeline::world_transform(&frame.objects, i));
        let x = n(o, "width", 100.) * 0.5;
        let y = n(o, "height", 100.) * 0.5;
        let quad = [
            transform.xy(-x, -y),
            transform.xy(x, -y),
            transform.xy(x, y),
            transform.xy(-x, y),
        ];
        if !quad.iter().flatten().all(|v| v.is_finite()) {
            continue;
        }
        let color = [75, 151, 218 + ((i % 4) * 9) as u8, 255];
        if let Some(image) = &mut image {
            for j in 0..4 {
                line(image, quad[j], quad[(j + 1) % 4], color);
            }
        }
        objects.push(json!({"id":o["id"],"type":o["type"],"quad":quad,"center":transform.xy(0.,0.),"alpha":alpha.clamp(0.,1.),"outline":color}));
    }
    let mut result = json!({"scene":s["id"],"revision":version(s),"mode":args["mode"],"time_ms":time,"kind":"layout","camera":frame.camera,"subtitle":frame.subtitle,"objects":objects});
    if let Some(image) = image {
        result["frame"] = png(image.width(), image.height(), image.as_raw())?;
    }
    Ok(result)
}

// Clip in normalized camera space before rasterizing; work is bounded by the output size.
fn line(image: &mut RgbaImage, a: [f32; 2], b: [f32; 2], color: [u8; 4]) {
    let a = a.map(f64::from);
    let b = b.map(f64::from);
    let d = [b[0] - a[0], b[1] - a[1]];
    let (mut start, mut end) = (0f64, 1f64);
    for axis in 0..2 {
        if d[axis] == 0. {
            if !(0. ..=1.).contains(&a[axis]) {
                return;
            }
        } else {
            let p = -a[axis] / d[axis];
            let q = (1. - a[axis]) / d[axis];
            start = start.max(p.min(q));
            end = end.min(p.max(q));
        }
    }
    if start > end {
        return;
    }
    let pixel = |t: f64| {
        [0, 1].map(|i| {
            (a[i] + d[i] * t).clamp(0., 1.)
                * f64::from(if i == 0 {
                    image.width() - 1
                } else {
                    image.height() - 1
                })
        })
    };
    let (p, q) = (pixel(start), pixel(end));
    let steps = (q[0] - p[0]).abs().max((q[1] - p[1]).abs()).ceil() as u32;
    for i in 0..=steps {
        let t = f64::from(i) / f64::from(steps.max(1));
        image.put_pixel(
            (p[0] + (q[0] - p[0]) * t).round() as u32,
            (p[1] + (q[1] - p[1]) * t).round() as u32,
            Rgba(color),
        );
    }
}
