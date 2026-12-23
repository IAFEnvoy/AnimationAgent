//! Editable local paths. Rasterization is deferred until the frame has been evaluated.
mod brush;
mod crossings;
pub(crate) use crossings::split_crossings;
mod raster;
pub(super) use raster::{MaskCache, Nested, key, projected};
mod morph;
use crate::timeline::{arr, n, st};
use image::RgbaImage;
use serde_json::{Value as V, json};
use tiny_skia as sk;

pub(crate) fn compatible(a: &V, b: &V) -> bool {
    let (a, b) = (arr(a, "styles"), arr(b, "styles"));
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a["kind"] == b["kind"]
                && a["stroke"] == b["stroke"]
                && arr(a, "stops").len() == arr(b, "stops").len()
                && arr(a, "paths")
                    .iter()
                    .chain(arr(b, "paths"))
                    .all(|p| arr(p, "points").len() >= 2)
                && (arr(a, "paths").len() == arr(b, "paths").len()
                    || arr(a, "paths").len().max(arr(b, "paths").len()) <= 512)
                && arr(a, "paths")
                    .iter()
                    .zip(arr(b, "paths"))
                    .all(|(p, q)| p["closed"] == q["closed"])
        })
}
// Exact quadratic subdivision keeps original key poses intact. Only the intermediate
// frame receives the extra points needed to match unequal segment counts.
fn subdivide(points: &[V], count: usize) -> Vec<V> {
    let segments = points.len() - 1;
    let mut out = vec![points[0].clone()];
    for (i, p) in points.windows(2).enumerate() {
        let steps = (i + 1) * count / segments - i * count / segments;
        let at = |axis: &str, control: &str, t: f32| {
            let (a, c, b) = (
                n(&p[0], axis, 0.),
                n(&p[1], control, 0.),
                n(&p[1], axis, 0.),
            );
            let u = 1. - t;
            (
                a * u * u + 2. * c * t * u + b * t * t,
                (c - a) * u + (b - c) * t,
            )
        };
        for j in 0..steps {
            let t = j as f32 / steps as f32;
            let end = (j + 1) as f32 / steps as f32;
            let (x, dx) = at("x", "cx", t);
            let (y, dy) = at("y", "cy", t);
            out.push(json!({"x":at("x","cx",end).0,"y":at("y","cy",end).0,"cx":x+dx/steps as f32,"cy":y+dy/steps as f32}));
        }
    }
    out
}
fn mix(a: &mut V, b: &V, t: f32) {
    match a {
        V::Number(x) => {
            if let Some(y) = b.as_f64() {
                let x = x.as_f64().unwrap_or(0.);
                *a = json!(x + (y - x) * t as f64)
            }
        }
        V::String(s) if s.starts_with('#') && b.is_string() => {
            let x = super::rgb(s);
            let y = super::rgb(b.as_str().unwrap());
            let c = |i: usize| ((x[i] + (y[i] - x[i]) * t) * 255.).round() as u8;
            *s = format!("#{:02x}{:02x}{:02x}", c(0), c(1), c(2));
        }
        V::Array(v)
            if v.len() >= 2
                && v[0]["x"].is_number()
                && b.as_array()
                    .is_some_and(|w| w.len() >= 2 && w.len() != v.len()) =>
        {
            let w = b.as_array().unwrap();
            if v.len() < w.len() {
                *v = subdivide(v, w.len() - 1);
                for (x, y) in v.iter_mut().zip(w) {
                    mix(x, y, t);
                }
            } else {
                let other = subdivide(w, v.len() - 1);
                for (x, y) in v.iter_mut().zip(&other) {
                    mix(x, y, t);
                }
            }
        }
        V::Array(v) => {
            if let Some(w) = b.as_array() {
                for (x, y) in v.iter_mut().zip(w) {
                    mix(x, y, t)
                }
            }
        }
        V::Object(obj) => {
            for (k, x) in obj {
                mix(x, &b[k], t)
            }
        }
        _ => {}
    }
}
fn color(s: &V) -> sk::Color {
    let [r, g, b, _] = super::rgb(st(s, "color"));
    sk::Color::from_rgba(r, g, b, n(s, "alpha", 1.).clamp(0., 1.)).unwrap()
}
fn transform(s: &V) -> sk::Transform {
    let m = &s["matrix"];
    sk::Transform::from_row(
        n(m, "a", 1.),
        n(m, "b", 0.),
        n(m, "c", 0.),
        n(m, "d", 1.),
        n(m, "tx", 0.),
        n(m, "ty", 0.),
    )
}
fn shader(s: &V) -> sk::Shader<'static> {
    let transform = transform(s);
    let spread = match st(s, "spread") {
        "repeat" => sk::SpreadMode::Repeat,
        "reflect" => sk::SpreadMode::Reflect,
        _ => sk::SpreadMode::Pad,
    };
    let mut stops = arr(s, "stops").iter().collect::<Vec<_>>();
    stops.sort_by(|a, b| n(a, "ratio", 0.).total_cmp(&n(b, "ratio", 0.)));
    let stops = stops
        .into_iter()
        .map(|s| sk::GradientStop::new(n(s, "ratio", 0.).clamp(0., 1.), color(s)))
        .collect();
    let r = 819.2;
    match st(s, "kind") {
        "LinearGradient" => sk::LinearGradient::new(
            sk::Point::from_xy(-r, 0.),
            sk::Point::from_xy(r, 0.),
            stops,
            spread,
            transform,
        ),
        "RadialGradient" => sk::RadialGradient::new(
            sk::Point::from_xy(n(s, "focal", 0.).clamp(-0.999, 0.999) * r, 0.),
            sk::Point::from_xy(0., 0.),
            r,
            stops,
            spread,
            transform,
        ),
        _ => None,
    }
    .unwrap_or_else(|| sk::Shader::SolidColor(color(s)))
}
#[derive(Default)]
pub(crate) struct BitmapCache {
    root: std::path::PathBuf,
    pixmaps: std::collections::HashMap<String, (u64, sk::Pixmap)>,
    paths: std::collections::HashMap<[u8; 32], std::sync::Arc<sk::Path>>,
    points: usize,
    clock: u64,
    bytes: usize,
}
impl BitmapCache {
    // Local geometry only: instance transforms, paints and animation clocks stay independent.
    fn path(&mut self, s: &V) -> Option<std::sync::Arc<sk::Path>> {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        serde_json::to_writer(&mut hash, &s["paths"]).ok()?;
        let key: [u8; 32] = hash.finalize().into();
        if let Some(path) = self.paths.get(&key) {
            return Some(path.clone());
        }
        let mut pb = sk::PathBuilder::new();
        for path in arr(s, "paths") {
            let pts = arr(path, "points");
            for (j, p) in pts.iter().enumerate() {
                let (x, y) = (n(p, "x", 0.), n(p, "y", 0.));
                if j == 0 {
                    pb.move_to(x, y)
                } else {
                    pb.quad_to(n(p, "cx", x), n(p, "cy", y), x, y)
                }
            }
            if path["closed"] == true {
                pb.close()
            }
        }

        let path = std::sync::Arc::new(pb.finish()?);
        let count = path.points().len();
        if count <= 500_000 {
            if self.points + count > 500_000 || self.paths.len() >= 4096 {
                self.paths.clear();
                self.points = 0;
            }
            self.points += count;
            self.paths.insert(key, path.clone());
        }
        Some(path)
    }

    fn trim(&mut self, budget: usize) {
        while self.bytes > budget {
            let Some(key) = self
                .pixmaps
                .iter()
                .min_by_key(|(_, (tick, _))| *tick)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some((_, pixmap)) = self.pixmaps.remove(&key) {
                self.bytes -= pixmap.data().len();
            }
        }
    }
    fn load(&mut self, root: &std::path::Path, url: &str) -> Option<&sk::Pixmap> {
        if self.root != root {
            *self = Self {
                root: root.to_owned(),
                ..Default::default()
            };
        }
        self.clock = self.clock.wrapping_add(1);
        if !self.pixmaps.contains_key(url) {
            let mut img = image::open(super::resolve(root, url).ok()?)
                .ok()?
                .into_rgba8();
            let dims = sk::IntSize::from_wh(img.width(), img.height())?;
            for pixel in img.pixels_mut() {
                let a = pixel[3] as u16;
                for c in &mut pixel.0[..3] {
                    *c = ((*c as u16 * a + 127) / 255) as u8;
                }
            }
            let bitmap = sk::Pixmap::from_vec(img.into_raw(), dims)?;
            let size = bitmap.data().len();
            self.trim((128_usize * 1024 * 1024).saturating_sub(size));
            self.bytes += size;
            self.pixmaps.insert(url.to_owned(), (self.clock, bitmap));
        }
        let (tick, bitmap) = self.pixmaps.get_mut(url)?;
        *tick = self.clock;
        Some(bitmap)
    }
}
#[cfg(test)]
pub(crate) fn draw(
    o: &V,
    limit: f32,
    root: &std::path::Path,
    project: &V,
    cache: &mut BitmapCache,
) -> Option<RgbaImage> {
    let v = &o["aaVector"];
    let w = n(v, "w", 1.).max(0.01);
    let h = n(v, "h", 1.).max(0.01);
    let scale = limit / w.max(h);
    draw_sized(
        o,
        [(w * scale).ceil() as u32, (h * scale).ceil() as u32],
        root,
        project,
        cache,
    )
}

pub(super) fn draw_sized(
    o: &V,
    size: [u32; 2],
    root: &std::path::Path,
    project: &V,
    cache: &mut BitmapCache,
) -> Option<RgbaImage> {
    if !o["aaVector"].is_object() && o["type"] == "mask" && o["content"].is_string() {
        // XFL changes type to mask but retains the original text box and font.
        // Shape at the original size before resampling so wrapping never changes.
        let mut style = o.clone();
        style["dropShadow"] = json!(false);
        let img = super::text_image(&style, st(o, "content"));
        return Some(image::imageops::resize(
            &img,
            size[0],
            size[1],
            image::imageops::FilterType::Triangle,
        ));
    }
    if !o["aaVector"].is_object() {
        let limit = size[0].max(size[1]);
        let bitmap = cache.load(root, st(super::asset(project, o), "url"))?;
        let img = RgbaImage::from_raw(bitmap.width(), bitmap.height(), bitmap.data().to_vec())?;
        if img.width().max(img.height()) <= limit {
            return Some(img);
        }
        return Some(image::imageops::thumbnail(&img, limit, limit));
    }
    let v = &o["aaVector"];
    let i = n(o, "_vectorFrom", 0.) as usize;
    let a = arr(v, "frames").get(i)?;
    let t = n(o, "_vectorMix", 0.).clamp(0., 1.);
    let mixed;
    let frame = if t > 0.
        && n(o, "_vectorTo", 0.) as usize != i
        && let Some(b) = arr(v, "frames").get(n(o, "_vectorTo", 0.) as usize)
        && compatible(a, b)
    {
        mixed = morph::interpolate(a, b, t);
        &mixed
    } else {
        a
    };
    let w = n(v, "w", 1.).max(0.01);
    let h = n(v, "h", 1.).max(0.01);
    let [width, height] = size.map(|v| v.max(1));
    let mut pm = sk::Pixmap::new(width, height)?;
    let (sx, sy) = (width as f32 / w, height as f32 / h);
    let tr = sk::Transform::from_row(sx, 0., 0., sy, -n(v, "x", 0.) * sx, -n(v, "y", 0.) * sy);
    for s in arr(frame, "styles") {
        let Some(path) = cache.path(s) else { continue };
        let mut clip = None;
        let shader = if s["kind"] == "BitmapFill" {
            let bitmap = cache.load(root, st(super::asset(project, s), "url"))?;
            let transform = transform(s);
            let spread = if s["clip"] == true {
                let bounds =
                    sk::Rect::from_xywh(0., 0., bitmap.width() as f32, bitmap.height() as f32)?;
                let border = sk::PathBuilder::from_rect(bounds).transform(transform)?;
                let mut mask = sk::Mask::new(width, height)?;
                mask.fill_path(&border, sk::FillRule::Winding, true, tr);
                clip = Some(mask);
                sk::SpreadMode::Pad
            } else {
                sk::SpreadMode::Repeat
            };
            let filter = if s["smooth"] == true {
                sk::FilterQuality::Bilinear
            } else {
                sk::FilterQuality::Nearest
            };
            sk::Pattern::new(
                bitmap.as_ref(),
                spread,
                filter,
                n(s, "alpha", 1.).clamp(0., 1.),
                transform,
            )
        } else {
            shader(s)
        };
        let paint = sk::Paint {
            shader,
            ..Default::default()
        };
        if s["stroke"] == true {
            if brush::textured(s, &mut pm, &paint, tr) {
                continue;
            }
            let dash = match st(s, "brush") {
                "DashedStroke" => sk::StrokeDash::new(
                    vec![
                        n(s, "dash", 6.).clamp(0.25, 300.),
                        n(s, "gap", 6.).clamp(0.25, 300.),
                    ],
                    0.,
                ),
                "DottedStroke" => {
                    sk::StrokeDash::new(vec![0.01, n(s, "spacing", 5.).clamp(0.25, 300.)], 0.)
                }
                _ => None,
            };
            let stroke = sk::Stroke {
                dash,
                width: n(s, "weight", 1.).clamp(0.05, 1024.),
                line_cap: match st(s, "caps") {
                    "none" => sk::LineCap::Butt,
                    "square" => sk::LineCap::Square,
                    _ => sk::LineCap::Round,
                },
                line_join: match st(s, "joints") {
                    "miter" => sk::LineJoin::Miter,
                    "bevel" => sk::LineJoin::Bevel,
                    _ => sk::LineJoin::Round,
                },
                miter_limit: n(s, "miter", 3.).clamp(1., 100.),
            };
            pm.stroke_path(&path, &paint, &stroke, tr, clip.as_ref());
        } else {
            pm.fill_path(&path, &paint, sk::FillRule::EvenOdd, tr, clip.as_ref());
        }
    }
    let mut bytes = pm.take();
    for p in bytes.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = (((*c as u32) * 255 + a / 2) / a).min(255) as u8
            }
        }
    }
    RgbaImage::from_raw(width, height, bytes)
}

#[test]
fn bitmap_pressure_keeps_recent_fills_and_separates_projects() {
    let mut cache = BitmapCache::default();
    for key in ["hot", "cold", "new"] {
        cache
            .pixmaps
            .insert(key.into(), (0, sk::Pixmap::new(1, 1).unwrap()));
        cache.bytes += 4;
        assert!(cache.load(std::path::Path::new(""), key).is_some());
    }
    cache.load(std::path::Path::new(""), "hot").unwrap();
    cache.trim(8);
    assert_eq!(cache.bytes, 8);
    assert!(!cache.pixmaps.contains_key("cold"));
    assert!(
        cache
            .load(std::path::Path::new("another-project"), "hot")
            .is_none()
    );
    assert_eq!(cache.bytes, 0);
}

#[test]
fn shared_geometry_keeps_edits_local() {
    let mut cache = BitmapCache::default();
    let mut style = json!({"paths":[{"points":[{"x":0},{"x":12}]}]});
    let a = cache.path(&style).unwrap();
    style["alpha"] = json!(0.4);
    let b = cache.path(&style).unwrap();
    assert!(std::sync::Arc::ptr_eq(&a, &b));
    style["paths"][0]["points"][1]["x"] = json!(24);
    let c = cache.path(&style).unwrap();
    assert!(!std::sync::Arc::ptr_eq(&a, &c));
    assert_eq!(a.bounds().width(), 12.);
}
