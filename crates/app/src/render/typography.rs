use super::*;
use cosmic_text::{
    Align, Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, Weight,
};
use unicode_segmentation::UnicodeSegmentation;
pub(super) struct Typography {
    pub(super) system: FontSystem,
    pub(super) cache: SwashCache,
}
pub(super) fn font_system() -> FontSystem {
    let mut system = FontSystem::new();
    let Ok(exe) = std::env::current_exe() else {
        return system;
    };
    let Some(dir) = exe.parent() else {
        return system;
    };
    let mut fonts = dir.join("fonts");
    if !fonts.is_dir()
        && let Some(target) = dir.ancestors().take(3).find(|p| p.ends_with("target"))
    {
        fonts = target.join("../fonts");
    }
    for name in ["LXGWWenKai", "MaShanZheng", "ZCOOLQingKeHuangYou"] {
        let _ = system
            .db_mut()
            .load_font_file(fonts.join(format!("{name}-Regular.ttf")));
    }
    system
}

#[derive(Default)]
struct VerticalColumn {
    text: String,
    highlight: Option<usize>,
}

fn vertical_columns(
    content: &str,
    rows: usize,
    limit: usize,
    highlight: Option<usize>,
) -> Vec<VerticalColumn> {
    let mut columns = vec![VerticalColumn::default()];
    let mut row = 0;
    let mut glyphs = content.grapheme_indices(true).peekable();
    while let Some((start, g)) = glyphs.next() {
        let newline = matches!(g, "\r" | "\n" | "\r\n");
        if newline || row == rows {
            if columns.len() >= limit {
                break;
            }
            columns.push(VerticalColumn::default());
            row = 0;
            if newline {
                continue;
            }
        }
        let col = columns.last_mut().unwrap();
        if row > 0 {
            col.text.push('\n');
        }
        let mark = |col: &mut VerticalColumn, start, g: &str| {
            if highlight.is_some_and(|i| (start..start + g.len()).contains(&i)) {
                col.highlight = Some(col.text.len());
            }
        };
        mark(col, start, g);
        if g.len() == 1
            && g.as_bytes()[0].is_ascii_digit()
            && let Some((next, digit)) =
                glyphs.next_if(|&(_, s)| s.len() == 1 && s.as_bytes()[0].is_ascii_digit())
        {
            col.text.push_str(g);
            mark(col, next, digit);
            col.text.push_str(digit);
        } else {
            col.text.push_str(match g {
                "（" => "︵",
                "）" => "︶",
                "「" => "﹁",
                "」" => "﹂",
                "『" => "﹃",
                "』" => "﹄",
                "【" => "︻",
                "】" => "︼",
                "《" => "︽",
                "》" => "︾",
                "…" => "︙",
                "—" => "︱",
                _ => g,
            });
        }
        row += 1;
    }
    columns
}
// Keep byte slicing aligned with the original strings. A typewriter reveal is a
// prefix; arbitrary edits must fall back to the object's current plain style.
fn rich_spans<'a>(o: &'a V, content: &str) -> Option<Vec<(&'a str, Attrs<'a>)>> {
    let runs = arr(o, "aaTextRuns");
    let first = runs.first()?;
    let original = st(o, "content");
    if o["_column"] == true || !original.starts_with(content) || content.is_empty() {
        return None;
    }
    let mut offset = 0;
    let mut spans = Vec::new();
    let highlight = o["_highlight"].as_u64().map(|i| i as usize);
    for span in runs {
        let text = st(span, "text");
        if !original.get(offset..)?.starts_with(text) {
            return None;
        }
        let visible = text.get(..text.len().min(content.len().saturating_sub(offset)))?;
        if !visible.is_empty() {
            // Inspector overrides of a base attribute apply to the whole field.
            let source = |key: &str| {
                if o[key] != first[key] && !o[key].is_null() {
                    o
                } else {
                    span
                }
            };
            let size = n(source("fontSize"), "fontSize", 16.).clamp(1., 500.);
            let family = st(source("fontFamily"), "fontFamily");
            let [r, g, b, _] = rgb(st(source("color"), "color"));
            let alpha = (n(span, "fillAlpha", 1.).clamp(0., 1.) * 255.).round() as u8;
            let attrs = Attrs::new()
                .metadata(usize::from(span["underline"] == true))
                .family(if family.is_empty() {
                    Family::SansSerif
                } else {
                    Family::Name(family)
                })
                .metrics(Metrics::new(
                    size,
                    n(source("lineHeight"), "lineHeight", size * 1.2).clamp(1., 4096.),
                ))
                .letter_spacing(n(source("letterSpacing"), "letterSpacing", 0.) / size)
                .weight(if source("fontWeight")["fontWeight"] == "bold" {
                    Weight::BOLD
                } else {
                    Weight::NORMAL
                })
                .style(if source("fontStyle")["fontStyle"] == "italic" {
                    cosmic_text::Style::Italic
                } else {
                    cosmic_text::Style::Normal
                })
                .color(Color::rgba(
                    (r * 255.) as u8,
                    (g * 255.) as u8,
                    (b * 255.) as u8,
                    alpha,
                ));
            if let Some(i) = highlight.and_then(|h| h.checked_sub(offset))
                && let Some(tail) = visible.get(i..)
                && let Some(c) = tail.chars().next()
            {
                if i > 0 {
                    spans.push((&visible[..i], attrs.clone()));
                }
                spans.push((
                    &tail[..c.len_utf8()],
                    attrs.clone().color(Color::rgba(255, 204, 55, alpha)),
                ));
                if tail.len() > c.len_utf8() {
                    spans.push((&tail[c.len_utf8()..], attrs));
                }
            } else {
                spans.push((visible, attrs));
            }
        }
        offset += text.len();
    }
    (offset == original.len() && !spans.is_empty()).then_some(spans)
}

impl Typography {
    pub(super) fn draw(&mut self, o: &V, content: &str) -> RgbaImage {
        let w = n(o, "width", 1000.).clamp(1., 4096.) as u32;
        let h = n(o, "height", 150.).clamp(1., 4096.) as u32;
        let size = n(o, "fontSize", 48.).clamp(1., 500.);
        if o["writingMode"] == "vertical" {
            let pitch = n(o, "lineHeight", size * 1.2).round().clamp(1., 4096.) as u32;
            let step = (size + n(o, "letterSpacing", 0.)).clamp(1., 4096.);
            let rows = if o["wordWrap"] == false {
                usize::MAX
            } else {
                ((h as f32 / step).floor() as usize).max(1)
            };
            let highlight = o["_highlight"]
                .as_u64()
                .and_then(|i| usize::try_from(i).ok());
            let columns = vertical_columns(content, rows, w.div_ceil(pitch) as usize, highlight);
            let width = columns.len() as i64 * pitch as i64;
            let left = match st(o, "align") {
                "left" => 0,
                "right" => w as i64 - width,
                _ => (w as i64 - width) / 2,
            };
            let mut style = o.clone();
            style["writingMode"] = json!("horizontal");
            style["width"] = json!(pitch);
            style["lineHeight"] = json!(step);
            style["letterSpacing"] = json!(0);
            style["wordWrap"] = json!(false);
            style["align"] = json!("center");
            style["_column"] = json!(true);
            let mut image = RgbaImage::new(w, h);
            for (i, column) in columns.iter().rev().enumerate() {
                if !column.text.is_empty() {
                    style["_highlight"] = json!(column.highlight);
                    image::imageops::overlay(
                        &mut image,
                        &self.draw(&style, &column.text),
                        left + i as i64 * pitch as i64,
                        0,
                    );
                }
            }
            return image;
        }
        let available = |name: &str| {
            self.system
                .db()
                .faces()
                .any(|f| f.families.iter().any(|(n, _)| n == name))
        };
        let family = match st(o, "fontFamily") {
            "" => Family::SansSerif,
            "Noto Sans SC" if !available("Noto Sans SC") => {
                if available("Microsoft YaHei") {
                    Family::Name("Microsoft YaHei")
                } else {
                    Family::SansSerif
                }
            }
            "Noto Serif SC" if !available("Noto Serif SC") => {
                if available("SimSun") {
                    Family::Name("SimSun")
                } else {
                    Family::Serif
                }
            }
            name => Family::Name(name),
        };
        let mut buf = Buffer::new(
            &mut self.system,
            Metrics::new(size, n(o, "lineHeight", size * 1.2).max(1.)),
        );
        buf.set_size(&mut self.system, Some(w as f32), Some(h as f32));
        if o["wordWrap"] == false {
            buf.set_wrap(&mut self.system, cosmic_text::Wrap::None);
        }
        let mut features = cosmic_text::FontFeatures::new();
        if o["_column"] == true {
            for tag in [b"vert", b"vrt2"] {
                features.enable(cosmic_text::FeatureTag::new(tag));
            }
        }
        let attrs = Attrs::new()
            .font_features(features)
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
            "justify" => Align::Justified,
            _ => Align::Center,
        };
        let spans = rich_spans(o, content);
        if let Some(runs) = &spans {
            buf.set_rich_text(
                &mut self.system,
                runs.iter().cloned(),
                &attrs,
                Shaping::Advanced,
                Some(align),
            );
            if o["align"] == o["aaTextRuns"][0]["align"] {
                let mut line = 0;
                let mut start = true;
                for run in arr(o, "aaTextRuns") {
                    for chunk in st(run, "text").split_inclusive('\n') {
                        if start && let Some(row) = buf.lines.get_mut(line) {
                            row.set_align(Some(match st(run, "align") {
                                "right" => Align::Right,
                                "center" => Align::Center,
                                "justify" => Align::Justified,
                                _ => Align::Left,
                            }));
                        }
                        start = chunk.ends_with('\n');
                        line += usize::from(start);
                    }
                }
            }
        } else {
            buf.set_text(
                &mut self.system,
                content,
                &attrs,
                Shaping::Advanced,
                Some(align),
            );
        }
        buf.shape_until_scroll(&mut self.system, false);
        let height = buf
            .layout_runs()
            .last()
            .map(|r| r.line_top + r.line_height)
            .unwrap_or(0.);
        let offset = if o["_column"] == true || o["aaTextTop"] == true {
            0
        } else {
            ((h as f32 - height) / 2.).max(0.) as i32
        };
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
                && spans.is_none()
                && let Some(i) = o["_highlight"].as_u64().map(|v| v as usize)
                && let Some(tail) = content.get(i..)
                && let Some(cluster) = tail.graphemes(true).next()
            {
                let len = cluster.len();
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
            let shadow = if index == 0 && o["dropShadow"] == true {
                n(o, "aaShadowAlpha", 1.).clamp(0., 1.)
            } else {
                1.
            };
            let base = Color::rgb((r * 255.) as u8, (g * 255.) as u8, (b * 255.) as u8);
            let mut paint = |x: i32, y: i32, ww: u32, hh: u32, color: Color| {
                for yy in 0..hh {
                    for xx in 0..ww {
                        let x = (x + dx + xx as i32) as u32;
                        let y = (y + dy + offset + yy as i32) as u32;
                        if let Some(px) = out.get_pixel_mut_checked(x, y) {
                            let mut rgba = [color.r(), color.g(), color.b(), color.a()];
                            if index != last && spans.is_some() {
                                rgba[..3].copy_from_slice(&[
                                    (r * 255.) as u8,
                                    (g * 255.) as u8,
                                    (b * 255.) as u8,
                                ]);
                            }
                            if shadow < 1. {
                                rgba[3] = (rgba[3] as f32 * shadow).round() as u8;
                            }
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
            };
            if spans.is_some() {
                // Swash replaces the source alpha with glyph coverage. Multiply
                // the two here so translucent runs retain their own opacity.
                for line in buf.layout_runs() {
                    for glyph in line.glyphs {
                        let ink = glyph.color_opt.unwrap_or(base);
                        if ink.a() == 0 {
                            continue;
                        }
                        let physical = glyph.physical((0., line.line_y), 1.);
                        self.cache.with_pixels(
                            &mut self.system,
                            physical.cache_key,
                            ink,
                            |x, y, c| {
                                let alpha =
                                    ((u16::from(c.a()) * u16::from(ink.a()) + 127) / 255) as u8;
                                paint(
                                    physical.x + x,
                                    physical.y + y,
                                    1,
                                    1,
                                    Color::rgba(c.r(), c.g(), c.b(), alpha),
                                );
                            },
                        );
                        if glyph.metadata == 1 {
                            paint(
                                glyph.x.round() as i32,
                                (line.line_y + glyph.font_size * 0.08).round() as i32,
                                glyph.w.ceil().clamp(0., w as f32) as u32,
                                (glyph.font_size / 16.).round().max(1.) as u32,
                                ink,
                            );
                        }
                    }
                }
            } else {
                buf.draw(&mut self.system, &mut self.cache, base, paint);
            }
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
fn bundled_fonts_render_distinct_chinese_text() {
    let mut t = Typography {
        system: font_system(),
        cache: SwashCache::new(),
    };
    let mut images = Vec::new();
    for name in ["LXGW WenKai", "Ma Shan Zheng", "ZCOOL QingKe HuangYou"] {
        assert!(
            t.system
                .db()
                .faces()
                .any(|f| f.families.iter().any(|(n, _)| n == name)),
            "{name}"
        );
        let img = t.draw(&json!({"fontFamily": name, "color":"#ffffff"}), "动画字幕");
        assert!(img.pixels().any(|p| p[3] > 0));
        assert!(!images.contains(&img));
        images.push(img);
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

#[test]
fn vertical_wrap_and_text_picking() {
    let columns = |text, rows, limit| {
        vertical_columns(text, rows, limit, None)
            .into_iter()
            .map(|column| column.text)
            .collect::<Vec<_>>()
    };
    assert_eq!(columns("第12集A", 3, 2), ["第\n12\n集", "A"]);
    assert_eq!(
        columns("（👩‍🚀e\u{301}）\r\nX", 2, 3),
        ["︵\n👩‍🚀", "e\u{301}\n︶", "X"]
    );
    assert_eq!(columns("AB\n\nC", usize::MAX, 3), ["A\nB", "", "C"]);
    let style = json!({"writingMode":"vertical","width":120,"height":64,"fontSize":24,"lineHeight":40,"letterSpacing":8,"color":"#ffffff","align":"right"});
    let img = text_image(&style, "ABA");
    let hit = Hit {
        id: "t".into(),
        transform: Aff(1., 0., 0., 0., 1., 0.),
        parent: Aff(1., 0., 0., 0., 1., 0.),
        ellipse: false,
        background: None,
        alpha: transform::AlphaMap::from_image(&img),
        clips: vec![],
    };
    assert!(!hit.covers(-0.4, 0.));
    for start in [40, 80] {
        assert!(img.enumerate_pixels().any(|(x, y, p)| x >= start
            && x < start + 40
            && p[3] > 0
            && hit.covers((x as f32 + 0.5) / 120. - 0.5, (y as f32 + 0.5) / 64. - 0.5)));
    }
}

#[test]
fn vertical_highlight_tracks_graphemes_through_column_breaks() {
    let text = "第12\r\n（e\u{301}）";
    let highlights = |at| {
        vertical_columns(text, 2, 3, Some(at))
            .into_iter()
            .map(|column| column.highlight)
            .collect::<Vec<_>>()
    };
    assert_eq!(highlights(text.find('2').unwrap()), [Some(5), None, None]);
    assert_eq!(
        highlights(text.find('\u{301}').unwrap()),
        [None, Some(4), None]
    );
    assert_eq!(highlights(text.find('）').unwrap()), [None, None, Some(0)]);
    assert_eq!(highlights(text.find('\r').unwrap()), [None, None, None]);
}

#[test]
fn vertical_text_wraps_right_to_left_in_bundled_fonts() {
    let mut t = Typography {
        system: font_system(),
        cache: SwashCache::new(),
    };
    let mut style = json!({"writingMode":"vertical","width":120,"height":64,"fontSize":24,"lineHeight":40,"letterSpacing":8,"color":"#ffffff","align":"right"});
    let text = "第12集";
    style["_highlight"] = json!(text.find('集'));
    for name in ["LXGW WenKai", "Ma Shan Zheng", "ZCOOL QingKe HuangYou"] {
        style["fontFamily"] = json!(name);
        let image = t.draw(&style, text);
        let is_highlight = |p: &Rgba<u8>| p[3] > 0 && p[0] > p[2];
        assert!(
            image
                .enumerate_pixels()
                .any(|(x, _, p)| x >= 80 && p[3] > 0),
            "{name}"
        );
        assert!(
            image
                .enumerate_pixels()
                .any(|(x, _, p)| (40..80).contains(&x) && is_highlight(p)),
            "{name}"
        );
        assert!(
            image
                .enumerate_pixels()
                .all(|(x, _, p)| (40..80).contains(&x) || !is_highlight(p)),
            "{name}"
        );
    }
}

#[test]
fn rich_reveal_keeps_utf8_boundaries_and_respects_manual_edits() {
    let mut o = json!({"content":"文字ABC","aaTextRuns":[{"text":"文字","color":"#ff0000"},{"text":"ABC","color":"#0000ff","fontWeight":"bold"}]});
    let spans = rich_spans(&o, "文字A").unwrap();
    assert_eq!(spans.len(), 2);
    assert_eq!(spans[1].0, "A");
    assert_eq!(spans[1].1.weight, Weight::BOLD);
    o["color"] = json!("#00ff00");
    assert!(
        rich_spans(&o, "文字ABC")
            .unwrap()
            .iter()
            .all(|(_, a)| a.color_opt == Some(Color::rgb(0, 255, 0)))
    );
    o["content"] = json!("edited");
    assert!(rich_spans(&o, "edited").is_none());
}
#[test]
fn rich_text_draws_separate_colors_and_opacity() {
    let mut t = Typography {
        system: font_system(),
        cache: SwashCache::new(),
    };
    let o = json!({"width":240,"height":100,"content":"MMWW","aaTextRuns":[{"text":"MM","fontSize":32,"color":"#ff0000"},{"text":"WW","fontSize":38,"color":"#0000ff","fillAlpha":0.5}]});
    let img = t.draw(&o, "MMWW");
    assert!(img.pixels().any(|p| p[0] > 200 && p[3] > 180));
    let blue = img
        .pixels()
        .filter(|p| p[2] > 200)
        .map(|p| p[3])
        .max()
        .unwrap();
    assert!((100..=128).contains(&blue));
}
