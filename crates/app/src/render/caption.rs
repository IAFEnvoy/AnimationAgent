use super::*;
use cosmic_text::{Align, Attrs, Buffer, Color, Family, Metrics, Shaping, Weight, Wrap};
use image::{GrayImage, Pixel};

fn shape(t: &mut Typography, v: &V, text: &str, size: f32, width: f32) -> (Buffer, f32) {
    let line = (size * 1.3 + n(v, "lineGap", 0.).clamp(-8., 60.)).max(size);
    let mut buf = Buffer::new(&mut t.system, Metrics::new(size, line));
    buf.set_size(&mut t.system, Some(width), None);
    buf.set_wrap(
        &mut t.system,
        if v["wordWrap"] == false {
            Wrap::None
        } else {
            Wrap::WordOrGlyph
        },
    );
    let attrs = Attrs::new()
        .family(match st(v, "fontFamily") {
            "" => Family::SansSerif,
            name => Family::Name(name),
        })
        .weight(if v["fontWeight"] == "bold" {
            Weight::BOLD
        } else {
            Weight::NORMAL
        })
        .letter_spacing(n(v, "letterSpacing", 0.).clamp(-4., 30.) / size);
    let align = Some(match st(v, "align") {
        "left" => Align::Left,
        "right" => Align::Right,
        _ => Align::Center,
    });
    if let Some(i) = v["_highlight"].as_u64().map(|i| i as usize)
        && let Some(tail) = text.get(i..)
        && let Some(ch) = tail.chars().next()
    {
        let len = ch.len_utf8();
        buf.set_rich_text(
            &mut t.system,
            [
                (&text[..i], attrs.clone()),
                (&tail[..len], attrs.clone().color(Color::rgb(255, 204, 55))),
                (&tail[len..], attrs.clone()),
            ],
            &attrs,
            Shaping::Advanced,
            align,
        );
    } else {
        buf.set_text(&mut t.system, text, &attrs, Shaping::Advanced, align);
    }
    buf.shape_until_scroll(&mut t.system, false);
    (buf, line)
}

pub(crate) fn caption_metrics(v: &V, text: &str, width: f32) -> (f32, f32, usize) {
    type Cached = (V, String, f32, (f32, f32, usize));
    thread_local! {static LAST:std::cell::RefCell<Option<Cached>>=const{std::cell::RefCell::new(None)};}
    LAST.with_borrow_mut(|last| {
        let mut key = v.clone();
        for field in ["_highlight", "offsetX", "offsetY"] {
            key.as_object_mut().unwrap().remove(field);
        }
        if let Some((a, b, c, value)) = last
            && *a == key
            && b == text
            && *c == width
        {
            return *value;
        }
        let max = n(v, "maxLines", 3.).clamp(1., 8.) as usize;
        let mut size = n(v, "fontSize", 44.).clamp(12., 110.);
        let value = FONTS.with_borrow_mut(|t| {
            loop {
                let (buf, line) = shape(t, &key, text, size, width);
                let rows = buf.layout_runs().count().max(1);
                let fits = rows <= max && buf.layout_runs().all(|r| r.line_w <= width + 0.5);
                if fits || size <= 12. || v["autoShrink"] == false {
                    break (size, line, rows);
                }
                size = (size - 2.).max(12.);
            }
        });
        *last = Some((key, text.to_owned(), width, value));
        value
    })
}
fn color(v: &V, key: &str, opacity: &str) -> Rgba<u8> {
    let mut c = rgb(st(v, key)).map(|f| (f * 255.) as u8);
    c[3] = (n(v, opacity, 100.).clamp(0., 100.) * 2.55).round() as u8;
    Rgba(c)
}
fn paint(out: &mut RgbaImage, mask: &GrayImage, c: Rgba<u8>, dx: i32, dy: i32) {
    for (x, y, a) in mask.enumerate_pixels() {
        if a[0] == 0 {
            continue;
        }
        if let Some(p) = out.get_pixel_mut_checked((x as i32 + dx) as u32, (y as i32 + dy) as u32) {
            let mut ink = c;
            ink[3] = (c[3] as u16 * a[0] as u16 / 255) as u8;
            if ink[3] > 0 {
                p.blend(&ink);
            }
        }
    }
}

pub(super) fn draw(t: &mut Typography, v: &V, text: &str) -> RgbaImage {
    let w = n(v, "width", 1.).clamp(1., 4096.) as u32;
    let h = n(v, "height", 1.).clamp(1., 4096.) as u32;
    let size = n(v, "fontSize", 44.).clamp(12., 110.);
    let inner = n(v, "_inner", w as f32).clamp(1., 4096.);
    let inset = n(v, "_inset", 0.).round() as i32;
    let (buf, line) = shape(t, v, text, size, inner);
    let rows = n(v, "_rows", 3.).clamp(1., 8.) as usize;
    let skip = if let Some(index) = v["_highlight"].as_u64() {
        buf.layout_runs()
            .position(|r| {
                r.glyphs
                    .iter()
                    .any(|g| g.start <= index as usize && g.end > index as usize)
            })
            .map(|i| i / rows * rows)
    } else {
        None
    }
    .unwrap_or(n(v, "_skipRows", 0.) as usize);
    let shift = (skip as f32 * line).round() as i32;
    let top = ((h as f32 - rows as f32 * line) / 2.).max(0.).round() as i32;
    let mut mask = GrayImage::new(w, h);
    let mut gold = GrayImage::new(w, h);
    let mut lo = w;
    let mut hi = 0;
    buf.draw(
        &mut t.system,
        &mut t.cache,
        Color::rgb(255, 255, 255),
        |x, y, ww, hh, c| {
            for yy in y..y + hh as i32 {
                let yy = yy - shift;
                if yy < 0 || yy as f32 >= rows as f32 * line {
                    continue;
                }
                let skew = if v["fontStyle"] == "italic" {
                    ((line * 0.5 - yy as f32 % line) * 0.18) as i32
                } else {
                    0
                };
                for xx in x..x + ww as i32 {
                    let x = (xx + inset + skew) as u32;
                    let y = (yy + top) as u32;
                    if let Some(a) = mask.get_pixel_mut_checked(x, y)
                        && c.a() > 0
                    {
                        a[0] = a[0].max(c.a());
                        lo = lo.min(x);
                        hi = hi.max(x + 1);
                        if c.b() == 55 {
                            gold[(x, y)][0] = c.a();
                        }
                    }
                }
            }
        },
    );
    let mut out = RgbaImage::new(w, h);
    if v["background"] == true && hi > lo {
        let pad = n(v, "padX", 14.).clamp(0., 80.) as u32;
        let (l, r) = if v["backgroundMode"] == "fit" {
            (lo.saturating_sub(pad), (hi + pad).min(w))
        } else {
            (0, w)
        };
        let radius = n(v, "radius", 10.).clamp(0., (r - l).min(h) as f32 / 2.);
        let bg = color(v, "backgroundColor", "backgroundOpacity");
        for y in 0..h {
            for x in l..r {
                let dx = (radius - (x - l).min(r - 1 - x) as f32 - 0.5).max(0.);
                let dy = (radius - y.min(h - 1 - y) as f32 - 0.5).max(0.);
                if dx * dx + dy * dy <= radius * radius {
                    out[(x, y)] = bg;
                }
            }
        }
    }
    if v["dropShadow"] == true {
        let d = n(v, "dropShadowDistance", 4.).clamp(0., 40.);
        let a = n(v, "shadowAngle", 45.).to_radians();
        let blur = n(v, "shadowBlur", 0.).clamp(0., 20.);
        let blurred;
        let shadow = if blur > 0. {
            blurred = image::imageops::blur(&mask, blur);
            &blurred
        } else {
            &mask
        };
        paint(
            &mut out,
            shadow,
            color(v, "dropShadowColor", "shadowOpacity"),
            (a.cos() * d).round() as i32,
            (a.sin() * d).round() as i32,
        );
    }
    let radius = n(v, "strokeThickness", 3.).clamp(0., 10.) as i32;
    if radius > 0 {
        let mut edge = GrayImage::new(w, h);
        for (x, y, a) in mask.enumerate_pixels() {
            if a[0] == 0 {
                continue;
            }
            for dy in -radius..=radius {
                for dx in -radius..=radius {
                    if dx * dx + dy * dy <= radius * radius
                        && let Some(p) = edge
                            .get_pixel_mut_checked((x as i32 + dx) as u32, (y as i32 + dy) as u32)
                    {
                        p[0] = p[0].max(a[0]);
                    }
                }
            }
        }
        for (a, m) in edge.iter_mut().zip(mask.iter()) {
            *a = a.saturating_sub(*m);
        }
        paint(&mut out, &edge, color(v, "stroke", "strokeOpacity"), 0, 0);
    }
    let ink = color(v, "color", "opacity");
    if v["_highlight"].is_u64() {
        for (a, g) in mask.iter_mut().zip(gold.iter()) {
            *a = a.saturating_sub(*g);
        }
        paint(&mut out, &gold, Rgba([255, 204, 55, ink[3]]), 0, 0);
    }
    paint(&mut out, &mask, ink, 0, 0);
    out
}
