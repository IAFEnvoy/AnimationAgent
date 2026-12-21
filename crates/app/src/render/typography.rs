use super::*;
use cosmic_text::{
    Align, Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, Weight,
};
pub(super) struct Typography {
    pub(super) system: FontSystem,
    pub(super) cache: SwashCache,
}
impl Typography {
    pub(super) fn draw(&mut self, o: &V, content: &str) -> RgbaImage {
        let w = n(o, "width", 1000.).clamp(1., 4096.) as u32;
        let h = n(o, "height", 150.).clamp(1., 4096.) as u32;
        let size = n(o, "fontSize", 48.).clamp(1., 500.);
        let mut buf = Buffer::new(
            &mut self.system,
            Metrics::new(size, n(o, "lineHeight", size * 1.2).max(1.)),
        );
        buf.set_size(&mut self.system, Some(w as f32), Some(h as f32));
        let family = match st(o, "fontFamily") {
            "" => Family::SansSerif,
            name => Family::Name(name),
        };
        if o["wordWrap"] == false {
            buf.set_wrap(&mut self.system, cosmic_text::Wrap::None);
        }
        let attrs = Attrs::new()
            .letter_spacing(n(o, "letterSpacing", 0.) / size)
            .family(family)
            .weight(if o["fontWeight"] == "bold" {
                Weight::BOLD
            } else {
                Weight::NORMAL
            })
            .style(if o["fontStyle"] == "italic" {
                cosmic_text::Style::Italic
            } else {
                cosmic_text::Style::Normal
            });
        let align = match st(o, "align") {
            "left" => Align::Left,
            "right" => Align::Right,
            _ => Align::Center,
        };
        buf.set_text(
            &mut self.system,
            content,
            &attrs,
            Shaping::Advanced,
            Some(align),
        );
        buf.shape_until_scroll(&mut self.system, false);
        let height = buf
            .layout_runs()
            .last()
            .map(|r| r.line_top + r.line_height)
            .unwrap_or(0.);
        let offset = ((h as f32 - height) / 2.).max(0.) as i32;
        let mut out = RgbaImage::new(w, h);
        let border = n(o, "strokeThickness", 0.).clamp(0., 10.) as i32;
        let mut passes = vec![];

        if o["dropShadow"] == true {
            let d = n(o, "dropShadowDistance", 4.);
            let angle = n(o, "dropShadowAngle", std::f32::consts::FRAC_PI_4);
            passes.push((
                (angle.cos() * d).round() as i32,
                (angle.sin() * d).round() as i32,
                st(o, "dropShadowColor"),
            ));
        }
        if border > 0 {
            for i in 0..16 {
                let a = i as f32 * std::f32::consts::PI / 8.;
                passes.push((
                    (a.cos() * border as f32).round() as i32,
                    (a.sin() * border as f32).round() as i32,
                    st(o, "stroke"),
                ));
            }
        }
        passes.push((0, 0, st(o, "color")));
        let mut stops = arr(o, "gradientStops")
            .iter()
            .map(|stop| (n(stop, "offset", 0.), rgb(st(stop, "color"))))
            .collect::<Vec<_>>();
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        let rad = n(o, "gradientAngle", 0.).to_radians();
        let (sine, cos) = rad.sin_cos();
        let span = (w as f32 * cos.abs() + h as f32 * sine.abs()).max(1.);
        let last = passes.len() - 1;
        for (index, (dx, dy, c)) in passes.into_iter().enumerate() {
            if index == last
                && let Some(i) = o["_highlight"].as_u64().map(|v| v as usize)
                && let Some(tail) = content.get(i..)
                && let Some(c) = tail.chars().next()
            {
                let len = c.len_utf8();
                buf.set_rich_text(
                    &mut self.system,
                    [
                        (&content[..i], attrs.clone()),
                        (&tail[..len], attrs.clone().color(Color::rgb(255, 204, 55))),
                        (&tail[len..], attrs.clone()),
                    ],
                    &attrs,
                    Shaping::Advanced,
                    Some(align),
                );
                buf.shape_until_scroll(&mut self.system, false);
            }
            let gradient = index == last && o["fillType"] == "linear_gradient" && !stops.is_empty();
            let [r, g, b, _] = rgb(c);
            buf.draw(
                &mut self.system,
                &mut self.cache,
                Color::rgb((r * 255.) as u8, (g * 255.) as u8, (b * 255.) as u8),
                |x, y, ww, hh, color| {
                    for yy in 0..hh {
                        for xx in 0..ww {
                            let x = (x + dx + xx as i32) as u32;
                            let y = (y + dy + offset + yy as i32) as u32;
                            if let Some(px) = out.get_pixel_mut_checked(x, y) {
                                let mut rgba = [color.r(), color.g(), color.b(), color.a()];
                                if gradient {
                                    let pos = 0.5
                                        + ((x as f32 - w as f32 * 0.5) * cos
                                            + (y as f32 - h as f32 * 0.5) * sine)
                                            / span;
                                    let j = stops.partition_point(|v| v.0 < pos);
                                    let a = stops[j.saturating_sub(1)];
                                    let b = stops[j.min(stops.len() - 1)];
                                    let u = ((pos - a.0) / (b.0 - a.0).max(0.0001)).clamp(0., 1.);
                                    for (i, ch) in rgba[..3].iter_mut().enumerate() {
                                        *ch = ((a.1[i] + (b.1[i] - a.1[i]) * u) * 255.) as u8;
                                    }
                                }
                                image::Pixel::blend(px, &Rgba(rgba));
                            }
                        }
                    }
                },
            );
            if index == 0 && o["dropShadow"] == true {
                let radius = n(o, "dropShadowBlur", n(o, "shadowBlur", 0.)).clamp(0., 32.);
                if radius > 0. {
                    // Blur coverage, not straight RGB, to avoid black fringes on tinted shadows.
                    let alpha =
                        image::GrayImage::from_fn(w, h, |x, y| image::Luma([out[(x, y)][3]]));
                    let soft = image::imageops::blur(&alpha, radius.max(0.25));
                    for (p, a) in out.pixels_mut().zip(soft.pixels()) {
                        *p = Rgba([(r * 255.) as u8, (g * 255.) as u8, (b * 255.) as u8, a[0]]);
                    }
                }
            }
        }
        out
    }
}
#[test]
fn audit_multilingual_text_shadow_and_wrap() {
    let mut t = Typography {
        system: FontSystem::new(),
        cache: SwashCache::new(),
    };
    let mut o = json!({"width":320,"height":180,"color":"#ffffff","fontSize":28,"dropShadow":true,"dropShadowDistance":14,"dropShadowColor":"#ff0000","stroke":"#000000","strokeThickness":2});
    let hard = t.draw(&o, "动画 A123");
    o["dropShadowBlur"] = json!(4);
    let soft = t.draw(&o, "动画 A123");
    assert_ne!(hard, soft);
    let coverage = |img: &RgbaImage| img.pixels().filter(|p| p[3] > 0).count();
    assert!(coverage(&soft) > coverage(&hard));
    let wrapped = t.draw(&o, &"混排 English 123 ".repeat(150));
    assert_eq!(wrapped.dimensions(), (320, 180));
    assert!(coverage(&wrapped) > 0);
}
