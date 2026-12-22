//! Shared output-space layout for stage preview and encoding. Project data lives in meta.aaVideo.
use crate::{
    render::{self, Aff, Renderer},
    timeline::{self, arr, length, n, st},
};
use anyhow::{Context, Result, ensure};
use image::{Rgba, RgbaImage};
use serde_json::{Value as V, json};
use std::path::Path;

pub fn config(p: &V) -> &V {
    &p["meta"]["aaVideo"]
}
pub fn reserve(p: &V) -> f32 {
    let v = &config(p)["progress"];
    if v["enabled"] == true {
        n(v, "band", 10.).clamp(3., 25.) / 100.
    } else {
        0.
    }
}

pub struct Clock {
    pub ms: f32,
    pub progress: f32,
    show_watermark: bool,
    show_progress: bool,
}
impl Clock {
    pub fn sample(ms: f32, frames: u64, fps: f32) -> Self {
        let end = frames.saturating_sub(1) as f32 * 1000. / fps;
        Self {
            show_watermark: true,
            show_progress: true,
            ms: ms.clamp(0., end),
            progress: if end == 0. {
                0.
            } else {
                (ms / end).clamp(0., 1.)
            },
        }
    }
    pub fn for_scene(mut self, scene: &V) -> Self {
        if scene["aaVideoInsert"] == true {
            self.show_watermark = scene["aaShowWatermark"] != false;
            self.show_progress = scene["aaShowProgress"] != false;
        }
        self
    }
    pub fn preview(ep: &V, scene: usize, local: f32, fps: f32) -> Self {
        let scenes = arr(ep, "scenes");
        let total: f32 = scenes.iter().map(length).sum();
        let ms = scenes.iter().take(scene).map(length).sum::<f32>() + local.max(0.);
        Self::sample(ms, (total * fps / 1000.).ceil() as u64, fps)
            .for_scene(scenes.get(scene).unwrap_or(&V::Null))
    }
}

pub struct Paint {
    pub bounds: [f32; 4],
    pub color: [u8; 4],
    pub sprite: Option<usize>,
}
#[derive(Default)]
pub struct Art {
    pub sprites: Vec<RgbaImage>,
    watermark: Option<usize>,
    cursor: Option<(usize, usize, f32)>,
}

pub fn asset_key(root: &Path, p: &V) -> String {
    let v = config(p);
    let (w, g) = (&v["watermark"], &v["progress"]);
    let mark = if w["enabled"] == true {
        json!([w["kind"], w["text"], w["url"]])
    } else {
        V::Null
    };
    let cursor = if g["enabled"] == true {
        json!([
            g["kind"],
            g["url"],
            g["model"],
            g["animation"],
            g["cycleMs"]
        ])
    } else {
        V::Null
    };
    if mark.is_null() && cursor.is_null() {
        return String::new();
    }
    let model = template(p, st(g, "model"));
    format!(
        "{root:?}:{mark}:{cursor}:{}:{}",
        crate::editor::version(model),
        if !model.is_null() {
            crate::editor::version(&p["assets"])
        } else {
            String::new()
        }
    )
}

pub fn template<'a>(p: &'a V, id: &str) -> &'a V {
    arr(p, "compositeCharacters")
        .iter()
        .find(|m| !id.is_empty() && m["id"] == id)
        .unwrap_or(&V::Null)
}

pub fn animation_names(model: &V) -> Vec<String> {
    let mut names = std::collections::BTreeSet::new();
    for o in arr(model, "objects") {
        if let Some(map) = o["animations"].as_object() {
            for (id, def) in map {
                names.insert(
                    def["name"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .unwrap_or(id)
                        .to_owned(),
                );
            }
        }
    }
    names.into_iter().collect()
}

fn image_at(root: &Path, url: &str) -> Result<RgbaImage> {
    let path = render::resolve(root, url)?;
    let mut reader = image::ImageReader::open(path)?.with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    Ok(reader.decode()?.thumbnail(1024, 1024).into_rgba8())
}

impl Art {
    pub fn prepare(
        root: &Path,
        p: &V,
        devices: Option<(wgpu::Device, wgpu::Queue)>,
    ) -> Result<Self> {
        Self::prepare_checked(root, p, devices, |_| Ok(()))
    }

    /// For an offscreen caller: preflight each model cursor frame before its
    /// first media read. Static watermark/cursor files are checked by the caller.
    pub(crate) fn prepare_checked(
        root: &Path,
        p: &V,
        devices: Option<(wgpu::Device, wgpu::Queue)>,
        mut preflight: impl FnMut(&timeline::Frame) -> Result<()>,
    ) -> Result<Self> {
        let cfg = config(p);
        let mut art = Self::default();
        let w = &cfg["watermark"];
        if w["enabled"] == true {
            if w["kind"] == "image" {
                art.watermark = Some(art.sprites.len());
                art.sprites
                    .push(image_at(root, st(w, "url")).context("水印图片")?);
            } else {
                let text: String = st(w, "text")
                    .trim()
                    .chars()
                    .take(80)
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect();
                if !text.is_empty() {
                    let bitmap = render::text_image(
                        &json!({"width":4096,"height":95,"fontFamily":st(w, "fontFamily"),"fontSize":48,"fontWeight":"bold","align":"left","wordWrap":false,"color":"#ffffff","stroke":"#000000","strokeThickness":3}),
                        &text,
                    );
                    if let Some([x, y, w, h]) = alpha_bounds(&bitmap) {
                        art.watermark = Some(art.sprites.len());
                        art.sprites
                            .push(image::imageops::crop_imm(&bitmap, x, y, w, h).to_image());
                    }
                }
            }
        }
        let g = &cfg["progress"];
        if g["enabled"] == true {
            let start = art.sprites.len();
            let cycle = n(g, "cycleMs", 1000.).clamp(200., 3000.);
            match st(g, "kind") {
                "image" => art
                    .sprites
                    .push(image_at(root, st(g, "url")).context("进度游标图片")?),
                "model" => {
                    art.sprites
                        .extend(model_frames(root, p, g, cycle, devices, &mut preflight)?)
                }
                _ => {}
            }
            if art.sprites.len() > start {
                art.cursor = Some((start, art.sprites.len() - start, cycle));
            }
        }
        Ok(art)
    }
}

fn alpha_bounds(image: &RgbaImage) -> Option<[u32; 4]> {
    let (mut x0, mut y0, mut x1, mut y1) = (image.width(), image.height(), 0, 0);
    for (x, y, p) in image.enumerate_pixels() {
        if p.0[3] > 0 {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
    }
    (x1 > x0).then(|| [x0, y0, x1 - x0, y1 - y0])
}

fn model_frames(
    root: &Path,
    p: &V,
    g: &V,
    cycle: f32,
    devices: Option<(wgpu::Device, wgpu::Queue)>,
    preflight: &mut impl FnMut(&timeline::Frame) -> Result<()>,
) -> Result<Vec<RgbaImage>> {
    let model = template(p, st(g, "model"));
    let mut objs = arr(model, "objects").to_vec();
    ensure!(!objs.is_empty(), "找不到进度条角色模型");
    let model_root = st(model, "rootCompositeId");
    if let Some(top) = objs.iter_mut().find(|o| o["id"] == model_root) {
        top["parentId"] = V::Null;
        top["x"] = json!(0);
        top["y"] = json!(0);
    }
    let animation = st(g, "animation");
    if !animation.is_empty() {
        for o in &mut objs {
            if let Some(def) = o["animations"].as_object().and_then(|m| {
                m.iter()
                    .find(|(id, d)| *id == animation || d["name"] == animation)
            }) {
                let name = def.0.clone();
                o["initialAnimations"] = json!([{"name":name,"loop":true}]);
            }
        }
    }
    let side = 256;
    let mut renderer = if let Some((d, q)) = devices {
        Renderer::new(d, q, side, side)
    } else {
        Renderer::headless(side, side)?
    };
    renderer.transparent_output = true;
    let scene = json!({"setup":{"camera":{"x":0,"y":0,"width":256,"height":256},"objects":objs},"script":[]});
    let count = if animation.is_empty() {
        1
    } else {
        (cycle * 12. / 1000.).ceil() as usize
    };
    let mut frames = Vec::with_capacity(count);
    let mut bounds = [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ];
    for i in 0..count {
        let ms = cycle * i as f32 / count as f32;
        let frame = timeline::evaluate_with(root, p, &scene, ms, false, renderer.registry());
        preflight(&frame)?;
        for o in &frame.objects {
            if matches!(
                st(o, "type"),
                "composite" | "audio" | "camera" | "mask" | "light"
            ) || o["visible"] == false
                || o["spawned"] == false
            {
                continue;
            }
            let mut m = Aff::local(o);
            let mut parent = st(o, "parentId");
            for _ in 0..frame.objects.len() {
                let Some(a) = frame
                    .objects
                    .iter()
                    .find(|a| !parent.is_empty() && a["id"] == parent)
                else {
                    break;
                };
                m = Aff::local(a).mul(m);
                parent = st(a, "parentId");
            }
            let a = timeline::asset(p, o);
            let w = n(o, "width", n(a, "width", 100.)).abs() * 0.5;
            let h = n(o, "height", n(a, "height", 100.)).abs() * 0.5;
            for (x, y) in [(-w, -h), (-w, h), (w, -h), (w, h)] {
                let [x, y] = m.xy(x, y);
                bounds[0] = bounds[0].min(x);
                bounds[1] = bounds[1].min(y);
                bounds[2] = bounds[2].max(x);
                bounds[3] = bounds[3].max(y);
            }
        }
        frames.push(frame);
    }
    ensure!(bounds.iter().all(|v| v.is_finite()), "角色没有可渲染图层");
    let span = (bounds[2] - bounds[0]).max(bounds[3] - bounds[1]).max(1.) * 1.20;
    let camera = json!({"x":(bounds[0]+bounds[2])*0.5,"y":(bounds[1]+bounds[3])*0.5,"width":span,"height":span,"zoom":1});
    let mut result = Vec::with_capacity(count);
    let mut union = [side, side, 0, 0];
    for mut frame in frames {
        frame.camera = camera.clone();
        renderer.draw(root, p, &frame);
        ensure!(
            renderer.warning.is_empty(),
            "进度条角色：{}",
            renderer.warning
        );
        let mut img = RgbaImage::from_raw(side, side, renderer.pixels()?).context("无效角色帧")?;
        if let Some([x, y, w, h]) = alpha_bounds(&img) {
            union = [
                union[0].min(x),
                union[1].min(y),
                union[2].max(x + w),
                union[3].max(y + h),
            ];
        }
        for pixel in img.pixels_mut() {
            let a = u32::from(pixel[3]);
            if a > 0 {
                for c in &mut pixel.0[..3] {
                    *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        result.push(img);
    }
    ensure!(
        union[2] > union[0] && union[3] > union[1],
        "角色渲染结果为空"
    );
    Ok(result
        .into_iter()
        .map(|img| {
            image::imageops::crop_imm(
                &img,
                union[0],
                union[1],
                union[2] - union[0],
                union[3] - union[1],
            )
            .to_image()
        })
        .collect())
}

fn tint(v: &V, key: &str, fallback: [u8; 4]) -> [u8; 4] {
    let s = st(v, key);
    if s.is_empty() {
        return fallback;
    }
    let c = render::rgb(s);
    c.map(|x| (x * 255.).round() as u8)
}
fn bounce(start: f32, travel: f32, space: f32) -> f32 {
    if space <= 0. {
        return 0.;
    }
    let phase = (start + travel).rem_euclid(2. * space);
    phase.min(2. * space - phase)
}
fn size(image: &RgbaImage, max_w: f32, max_h: f32) -> (f32, f32) {
    let scale = (max_w / image.width() as f32).min(max_h / image.height() as f32);
    (image.width() as f32 * scale, image.height() as f32 * scale)
}

pub fn layout(p: &V, art: &Art, (w, h): (f32, f32), time: &Clock) -> Vec<Paint> {
    if w <= 0. || h <= 0. {
        return vec![];
    }
    let cfg = config(p);
    let mut out = Vec::with_capacity(5);
    let band = h * reserve(p);
    if let Some(id) = art.watermark.filter(|_| time.show_watermark) {
        let v = &cfg["watermark"];
        let (dw, dh) = size(
            &art.sprites[id],
            w * 0.88,
            h * n(v, "size", 6.).clamp(1., 40.) / 100.,
        );
        let edge = w.min(h) * 0.024;
        let speed = w.min(h) * n(v, "speed", 14.).clamp(1., 100.) / 100. * time.ms / 1000.;
        let (x, y) = if v["motion"] == "bounce" {
            (
                bounce((w - dw) * 0.21, speed, w - dw),
                bounce((h - dh) * 0.29, speed * 0.713, h - dh),
            )
        } else {
            (w - dw - edge, (h - dh - edge - band).max(0.))
        };
        out.push(Paint {
            bounds: [x, y, dw, dh],
            color: [
                255,
                255,
                255,
                (n(v, "opacity", 50.).clamp(0., 100.) * 2.55).round() as u8,
            ],
            sprite: Some(id),
        });
    }
    if time.show_progress && band > 0. {
        let v = &cfg["progress"];
        let thickness = (h * n(v, "thickness", 0.8).clamp(0.2, 5.) / 100.)
            .max(1.)
            .min(band * 0.45);
        let (sprite, dw, dh) = if let Some((start, count, cycle)) = art.cursor {
            let id = start
                + ((time.ms.rem_euclid(cycle) / cycle * count as f32) as usize).min(count - 1);
            let (dw, dh) = size(&art.sprites[id], w * 0.35, band - thickness);
            (Some(id), dw, dh)
        } else {
            let d = (band - thickness).min(w * 0.04);
            (None, d, d)
        };
        let x = (w - dw) * time.progress;
        let fill = tint(v, "fill", [132, 194, 255, 255]);
        out.push(Paint {
            bounds: [0., h - thickness, w, thickness],
            color: tint(v, "track", [20, 25, 34, 220]),
            sprite: None,
        });
        out.push(Paint {
            bounds: [0., h - thickness, w * time.progress, thickness],
            color: fill,
            sprite: None,
        });
        out.push(Paint {
            bounds: [x, h - thickness - dh, dw, dh],
            color: if sprite.is_some() { [255; 4] } else { fill },
            sprite,
        });
    }
    out
}

pub fn composite(frame: &mut RgbaImage, art: &Art, layers: &[Paint]) {
    use image::Pixel;
    for layer in layers {
        let [left, top, w, h] = layer.bounds;
        let (x, y) = (left.round() as u32, top.round() as u32);
        let w = ((left + w).round() as u32)
            .min(frame.width())
            .saturating_sub(x);
        let h = ((top + h).round() as u32)
            .min(frame.height())
            .saturating_sub(y);
        if w == 0 || h == 0 || layer.color[3] == 0 {
            continue;
        }
        if let Some(id) = layer.sprite {
            let src = image::imageops::resize(
                &art.sprites[id],
                w,
                h,
                image::imageops::FilterType::Triangle,
            );
            for (sx, sy, src) in src.enumerate_pixels() {
                let mut pixel = *src;
                pixel[3] = (u16::from(pixel[3]) * u16::from(layer.color[3]) / 255) as u8;
                frame.get_pixel_mut(x + sx, y + sy).blend(&pixel);
            }
        } else {
            let pixel = Rgba(layer.color);
            for yy in y..y + h {
                for xx in x..x + w {
                    frame.get_pixel_mut(xx, yy).blend(&pixel);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_overlay_clock_seam_and_exact_edges() {
        let p = json!({"meta":{"aaVideo":{"progress":{"enabled":true,"band":14,"thickness":1.3}}}});
        let ep = json!({"scenes":[{"script":[{"type":"action","duration":520}]},{"script":[{"type":"action","duration":500}]}]});
        let art = Art::default();
        let clock = |scene, ms| Clock::preview(&ep, scene, ms, 25.);
        assert_eq!(clock(0, 520.).progress, clock(1, 0.).progress);
        assert!(clock(1, 0.).progress > 0.5);
        for dims in [(161., 90.), (90., 161.)] {
            let a = layout(&p, &art, dims, &clock(0, 0.));
            let b = layout(&p, &art, dims, &clock(1, 480.));
            assert_eq!(a[2].bounds[0], 0.);
            assert!((b[2].bounds[0] + b[2].bounds[2] - dims.0).abs() < 1e-4);
            assert_eq!(b[1].bounds[2], dims.0);
            let mut frame =
                RgbaImage::from_pixel(dims.0 as u32, dims.1 as u32, Rgba([0, 0, 0, 255]));
            composite(&mut frame, &art, &b);
            assert_eq!(
                frame.get_pixel(0, frame.height() - 1).0,
                [132, 194, 255, 255]
            );
            assert_eq!(
                frame.get_pixel(frame.width() - 1, frame.height() - 1).0,
                [132, 194, 255, 255]
            );
        }
    }

    #[test]
    fn video_overlay_watermark_bounce_is_seekable_and_portable() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        RgbaImage::from_pixel(7, 3, Rgba([255, 0, 0, 255])).save(root.join("logo.png"))?;
        let mut p = json!({"meta":{"version":"2.0.0","aaVideo":{"watermark":{"enabled":true,"kind":"image","url":"logo.png","motion":"bounce","speed":90,"size":30,"opacity":50}}},"episodes":[]});
        let path = root.join("portable.aaproj");
        crate::package::write(&path, &p, Some(root), false)?;
        let pack = root.join("portable.aapack");
        crate::project::share::Plan::new(&path, None)?.write(&pack)?;
        std::fs::remove_file(root.join("logo.png"))?;
        let extracted = crate::project::share::unpack(&pack, &root.join("unpacked"), None)?;
        let loaded = crate::document::Document::open(&extracted)?;
        let art = Art::prepare(loaded.root(), &loaded.p, None)?;
        let at = |t| layout(&p, &art, (320., 180.), &Clock::sample(t, 100000, 25.))[0].bounds;
        assert_ne!(at(0.), at(500.));
        assert_eq!(at(3700.), at(3700.));
        assert_eq!(bounce(0., 320., 200.), 80.);
        for i in 0..1000 {
            let [x, y, w, h] = at(i as f32 * 31.);
            assert!(x >= 0. && y >= 0. && x + w <= 320.001 && y + h <= 180.001);
        }
        p["meta"]["aaVideo"]["watermark"]["motion"] = json!("fixed");
        let layers = layout(&p, &art, (320., 180.), &Clock::sample(0., 40, 25.));
        assert!(layers[0].bounds[0] > 140. && layers[0].bounds[1] > 100.);
        let [x, y, _, _] = layers[0].bounds;
        let mut frame = RgbaImage::from_pixel(320, 180, Rgba([0, 0, 0, 255]));
        composite(&mut frame, &art, &layers);
        assert!(
            (126..=129).contains(&frame.get_pixel(x.round() as u32 + 2, y.round() as u32 + 2)[0])
        );
        let text =
            json!({"meta":{"aaVideo":{"watermark":{"enabled":true,"text":"AnimationAgent"}}}});
        assert_eq!(Art::prepare(root, &text, None)?.sprites.len(), 1);
        Ok(())
    }

    #[test]
    fn video_overlay_subtitle_moves_above_band_only_when_needed() {
        use timeline::subtitles::layout;
        for dims in [(320, 180), (180, 320)] {
            let (w, h) = dims;
            let orig = json!({"anchor":"bc","margin":1});
            let shifted = json!({"anchor":"bc","margin":1,"_bottomReserve":0.18});
            let (_, _, _, old_y) = layout(&orig, "Test subtitle", w, h);
            let (styled, _, dh, new_y) = layout(&shifted, "Test subtitle", w, h);
            assert!(new_y < old_y);
            assert!(0.5 + new_y + n(&styled, "height", 0.) / (2. * dh) < 0.82);
            let top = json!({"anchor":"tc","margin":0});
            let mut top_with_band = top.clone();
            top_with_band["_bottomReserve"] = json!(0.18);
            assert_eq!(
                layout(&top, "Test subtitle", w, h).3,
                layout(&top_with_band, "Test subtitle", w, h).3
            );
        }
    }

    #[test]
    fn video_overlay_character_renders_transparent_animated_sprites() -> Result<()> {
        let p = json!({"meta":{"aaVideo":{"progress":{"enabled":true,"kind":"model","model":"walker","animation":"Walk","cycleMs":1000}}},"compositeCharacters":[{
            "id":"walker","rootCompositeId":"body","objects":[{"type":"composite","id":"body"},
                {"type":"prop","parentId":"body","id":"head","width":40,"height":88,"color":"#ff0000"},
                {"type":"prop","parentId":"body","id":"foot","y":50,"width":32,"height":24,"color":"#00ff00","animations":{"walk":{"name":"Walk","duration":1000,"tracks":[{"trackType":"transform","duration":1000,"keyframes":[{"time":0,"x":-25},{"time":0.5,"x":25},{"time":1,"x":-25}]}]}}}]}]});
        let root = Path::new(".");
        let art = Art::prepare(root, &p, None)?;
        assert_eq!(art.sprites.len(), 12);
        assert_ne!(art.sprites[0], art.sprites[6]);
        assert!(art.sprites[0].pixels().any(|p| p[3] == 0));
        assert!(art.sprites[0].pixels().any(|p| p.0 == [255, 0, 0, 255]));
        let at = |ms| layout(&p, &art, (640., 360.), &Clock::sample(ms, 100, 25.));
        assert_eq!(at(0.)[2].sprite, at(1000.)[2].sprite);
        assert_ne!(at(0.)[2].sprite, at(500.)[2].sprite);
        Ok(())
    }
}
