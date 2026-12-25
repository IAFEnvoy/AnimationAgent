use super::*;
use zeno::{Command, Point};
fn edges(el: Node) -> Option<Vec<Command>> {
    let mut out = vec![];
    for e in el.descendants().filter_map(|n| n.attribute("edges")) {
        if e.len() > 2 * MB {
            return None;
        }
        let mut s = e.trim();
        let mut last = None;
        while !s.is_empty() {
            let sign = s.as_bytes()[0];
            s = s.get(1..)?;
            if sign == b'S' {
                s = s
                    .trim_start_matches(|c: char| c.is_ascii_digit())
                    .trim_start();
                continue;
            }
            let mut read = || {
                if let Some(hex) = s.trim_start().strip_prefix('#') {
                    let len = hex
                        .find(|c: char| !c.is_ascii_hexdigit() && c != '.')
                        .unwrap_or(hex.len());
                    let (whole, frac) = hex[..len].split_once('.').unwrap_or((&hex[..len], ""));
                    if whole.len() > 6 || frac.len() > 2 {
                        return None;
                    }
                    let int = i32::from_str_radix(whole, 16).ok()?;
                    let signed = if int >= 0x800000 {
                        int - 0x1000000
                    } else {
                        int
                    };
                    let frac = if frac.is_empty() {
                        0.
                    } else {
                        u32::from_str_radix(frac, 16).ok()? as f32 / 16f32.powi(frac.len() as i32)
                    };
                    s = hex[len..].trim_start();
                    return Some((signed as f32 + frac) / 20.);
                }
                s = s.trim_start();
                let end = s
                    .find(|c: char| !c.is_ascii_digit() && !matches!(c, '-' | '.' | '+'))
                    .unwrap_or(s.len());
                let n = s[..end].parse::<f32>().ok()?;
                s = s[end..].trim_start();
                (n.abs() < 1e8).then_some(n / 20.)
            };
            let mut point = || Some(Point::new(read()?, read()?));
            let p = point()?;
            match sign {
                b'!' => {
                    if last != Some(p) {
                        out.push(Command::MoveTo(p));
                    }
                    last = Some(p);
                }
                b'|' | b'/' => {
                    out.push(Command::LineTo(p));
                    last = Some(p);
                }
                b'[' | b']' => {
                    let q = point()?;
                    out.push(Command::QuadTo(p, q));
                    last = Some(q);
                }
                _ => return None,
            }
            if out.len() > 65536 {
                return None;
            }
        }
    }
    (!out.is_empty()).then_some(out)
}
#[derive(Clone, Copy)]
struct Segment(Point, Point, Point);
fn segments(el: Node) -> Option<Vec<Segment>> {
    let mut from = None;
    let mut lines = vec![];
    for c in edges(el)? {
        match c {
            Command::MoveTo(p) => from = Some(p),
            Command::LineTo(p) => {
                let a = from?;
                lines.push(Segment(
                    a,
                    Point::new((a.x + p.x) * 0.5, (a.y + p.y) * 0.5),
                    p,
                ));
                from = Some(p)
            }
            Command::QuadTo(c, p) => {
                lines.push(Segment(from?, c, p));
                from = Some(p)
            }
            _ => return None,
        }
    }
    Some(lines)
}
fn contours(lines: &[Segment]) -> Vec<V> {
    // Order disconnected fragments by matching endpoints, starting at open ends.
    let id = |p: Point| ((p.x * 8192.).round() as i64, (p.y * 8192.).round() as i64);
    let mut outgoing = HashMap::<_, Vec<usize>>::new();
    let mut ends = BTreeSet::new();
    for (i, line) in lines.iter().enumerate().rev() {
        outgoing.entry(id(line.0)).or_default().push(i);
        ends.insert(id(line.2));
    }
    let mut used = vec![false; lines.len()];
    let mut paths = vec![];
    for start in (0..lines.len())
        .filter(|&i| !ends.contains(&id(lines[i].0)))
        .chain(0..lines.len())
    {
        if used[start] {
            continue;
        }
        let first = lines[start].0;
        let mut pts = vec![json!({"x":first.x,"y":first.y})];
        let mut last = first;
        while let Some(i) = outgoing.get_mut(&id(last)).and_then(Vec::pop) {
            used[i] = true;
            let Segment(_, c, b) = lines[i];
            pts.push(json!({"x":b.x,"y":b.y,"cx":c.x,"cy":c.y}));
            last = b;
            if id(last) == id(first) {
                break;
            }
        }
        paths.push(json!({"closed":id(last)==id(first),"points":pts}));
    }
    paths
}
const RADII: [&str; 4] = [
    "topLeftRadius",
    "topRightRadius",
    "bottomRightRadius",
    "bottomLeftRadius",
];
pub(super) fn custom(el: Node) -> bool {
    RADII.iter().any(|&k| el.has_attribute(k))
        || [
            "radius",
            "startAngle",
            "endAngle",
            "angleStart",
            "angleEnd",
            "innerRadius",
            "closePath",
        ]
        .iter()
        .any(|&k| el.has_attribute(k))
}
fn line(a: Point, b: Point) -> Segment {
    Segment(a, Point::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5), b)
}
// Intersections of adjacent tangents give editable quadratic handles. Reuse
// exact endpoints at seams so large coordinates do not open closed contours.
fn arc(center: Point, rx: f32, ry: f32, start: f32, sweep: f32, full: bool) -> Vec<Segment> {
    let count = (sweep.abs() / 22.5).ceil().clamp(1., 16.) as usize;
    let step = sweep.to_radians() / count as f32;
    let point = |i: f32, r: f32| {
        let (sin, cos) = (start.to_radians() + i * step).sin_cos();
        Point::new(center.x + rx * r * cos, center.y + ry * r * sin)
    };
    (0..count)
        .map(|i| {
            Segment(
                point(i as f32, 1.),
                point(i as f32 + 0.5, 1. / (step * 0.5).cos()),
                point(
                    if full && i + 1 == count {
                        0.
                    } else {
                        (i + 1) as f32
                    },
                    1.,
                ),
            )
        })
        .collect()
}
fn primitive(el: Node) -> Vec<Segment> {
    let x = num(el, "x", 0.);
    let y = num(el, "y", 0.);
    let w = num(el, "objectWidth", num(el, "width", 1.));
    let h = num(el, "objectHeight", num(el, "height", 1.));
    if el.has_tag_name("DOMOvalObject") {
        let center = Point::new(x + w * 0.5, y + h * 0.5);
        let start = num(el, "startAngle", num(el, "angleStart", 0.)).rem_euclid(360.);
        let end = num(el, "endAngle", num(el, "angleEnd", 360.));
        let mut sweep = (end - start).rem_euclid(360.);
        let full = sweep < 0.0001;
        if full {
            sweep = 360.;
        }
        let inner = (num(el, "innerRadius", 0.) / 100.).clamp(0., 1.);
        let close = !matches!(el.attribute("closePath"), Some("0" | "false"));
        let mut lines = arc(center, w * 0.5, h * 0.5, start, sweep, full);
        let a = lines[0].0;
        let b = lines.last().unwrap().2;
        if inner > 0. {
            let hole = arc(
                center,
                w * 0.5 * inner,
                h * 0.5 * inner,
                start + sweep,
                -sweep,
                full,
            );
            let end = hole.last().unwrap().2;
            if !full && close {
                lines.push(line(b, hole[0].0));
            }
            lines.extend(hole);
            if !full && close {
                lines.push(line(end, a));
            }
        } else if !full && close {
            lines.extend([line(b, center), line(center, a)]);
        }
        return lines;
    }
    let default = num(el, "radius", num(el, "topLeftRadius", 0.));
    let radii = RADII.map(|k| num(el, k, default).clamp(0., 0.5 * w.abs().min(h.abs())));
    let mut lines = Vec::new();
    let mut prev = Point::new(x + radii[0], y);
    for (idx, px, py, dx, dy, angle) in [
        (1, x + w, y, -1., 1., -90.),
        (2, x + w, y + h, -1., -1., 0.),
        (3, x, y + h, 1., -1., 90.),
        (0, x, y, 1., 1., 180.),
    ] {
        let r = radii[idx];
        let center = Point::new(px + dx * r, py + dy * r);
        let horizontal = Point::new(center.x, py);
        let vertical = Point::new(px, center.y);
        let (a, b) = if idx % 2 == 1 {
            (horizontal, vertical)
        } else {
            (vertical, horizontal)
        };
        if prev.x != a.x || prev.y != a.y {
            lines.push(line(prev, a));
        }
        if r > 0. {
            let mut corner = arc(center, r, r, angle, 90., false);
            corner[0].0 = a;
            corner.last_mut().unwrap().2 = b;
            lines.extend(corner);
        }
        prev = b;
    }
    lines
}
fn paint(el: Node, stroke: bool) -> Option<V> {
    let fill = el.descendants().find(|n| {
        matches!(
            n.tag_name().name(),
            "SolidColor" | "LinearGradient" | "RadialGradient" | "BitmapFill"
        )
    })?;
    let mut m = matrix(fill);
    if fill.has_tag_name("BitmapFill") && child(fill, "matrix").is_some() {
        m = Aff(m.0 / 20., m.1 / 20., m.2, m.3 / 20., m.4 / 20., m.5);
    }

    let style = el.descendants().find(|n| stroke_node(*n)).unwrap_or(el);
    let stops=fill.children().filter(|n|n.has_tag_name("GradientEntry")).map(|s|json!({"ratio":num(s,"ratio",0.),"color":s.attribute("color").unwrap_or("#000000"),"alpha":num(s,"alpha",1.)})).collect::<Vec<_>>();
    Some(
        json!({"kind":fill.tag_name().name(),"stroke":stroke,"color":fill.attribute("color").unwrap_or("#000000"),"alpha":num(fill,"alpha",1.),
 "brush":style.tag_name().name(),"dash":num(style,"dash1",6.),"gap":num(style,"dash2",6.),"spacing":num(style,"dotSpace",num(style,"spacing",5.)),
 "weight":num(style,"weight",1.),"caps":style.attribute("caps").unwrap_or("round"),"joints":style.attribute("joints").unwrap_or("round"),"miter":num(style,"miterLimit",3.),
 "matrix":{"a":m.0,"c":m.1,"tx":m.2,"b":m.3,"d":m.4,"ty":m.5},"spread":fill.attribute("spreadMethod").unwrap_or("pad"),"focal":num(fill,"focalPointRatio",0.),"stops":stops}),
    )
}

fn stroke_node(n: Node) -> bool {
    let name = n.tag_name().name();
    (name.ends_with("Stroke") && name != "Stroke") || matches!(name, "ArtBrush" | "PatternBrush")
}

fn brush_metadata(n: Node) -> bool {
    matches!(
        n.tag_name().name(),
        "ArtBrush" | "ArtBrushStroke" | "PatternBrush" | "PatternBrushStroke" | "PaintBrushStroke"
    ) || n.has_attribute("brushName")
        || n.has_attribute("brushID")
}

fn width_metadata(n: Node) -> bool {
    matches!(
        n.tag_name().name(),
        "WidthProfile"
            | "widthProfile"
            | "VariableWidthPoint"
            | "WidthPoint"
            | "PressurePoint"
            | "pressureCurve"
    ) || ["widthProfile", "pressure", "variableWidth"]
        .iter()
        .any(|&attr| {
            n.attribute(attr)
                .is_some_and(|v| !matches!(v, "" | "false" | "0"))
        })
}

impl Builder<'_> {
    pub(super) fn vector(&mut self, keys: &[Key], o: &mut V) -> Result<Option<[f32; 2]>> {
        let mut frames = vec![];
        let (mut x, mut y, mut r, mut b) = (
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        );
        let mut pad = 0f32;
        for key in keys {
            let el = key.el;
            if el.descendants().any(brush_metadata) {
                self.warn("艺术笔刷仅保留已有矢量轮廓和可用的基础描边");
            }
            if el.descendants().any(width_metadata) {
                self.warn("笔刷压力或变宽曲线未映射，保留已有轮廓或使用基础线宽");
            }
            let mut groups = BTreeMap::<(bool, u32), Vec<Segment>>::new();
            let mut styles = vec![];
            let simple = !el.has_tag_name("DOMShape");
            if simple {
                let lines = primitive(el);
                self.geometry(lines.len())?;
                groups.insert((true, 1), lines.clone());
                if !el.has_tag_name("DOMOvalObject")
                    || !matches!(el.attribute("closePath"), Some("0" | "false"))
                    || lines
                        .first()
                        .zip(lines.last())
                        .is_some_and(|(a, b)| a.0 == b.2)
                {
                    groups.insert((false, 1), lines);
                }
            }
            for edge in el.descendants().filter(|e| e.has_attribute("edges")) {
                let Some(lines) = segments(edge) else {
                    self.warn("部分矢量边无法解析");
                    continue;
                };
                self.geometry(lines.len())?;
                for (field, stroke, reverse) in [
                    ("fillStyle1", false, false),
                    ("fillStyle0", false, true),
                    ("strokeStyle", true, false),
                ] {
                    let i = num(edge, field, 0.) as u32;
                    if i == 0 {
                        continue;
                    }
                    let list = groups.entry((stroke, i)).or_default();
                    if reverse {
                        list.extend(lines.iter().rev().map(|&Segment(a, c, b)| Segment(b, c, a)))
                    } else {
                        list.extend_from_slice(&lines)
                    }
                }
            }
            for stroke in [false, true] {
                let tag = if stroke { "StrokeStyle" } else { "FillStyle" };
                let styles_xml = if simple {
                    let node = child(el, if stroke { "stroke" } else { "fill" });
                    node.or_else(|| (!stroke && child(el, "stroke").is_none()).then_some(el))
                        .into_iter()
                        .collect::<Vec<_>>()
                } else {
                    el.descendants()
                        .filter(|s| s.has_tag_name(tag))
                        .collect::<Vec<_>>()
                };
                for style in styles_xml {
                    let Some(lines) = groups.remove(&(stroke, num(style, "index", 1.) as u32))
                    else {
                        continue;
                    };
                    let Some(mut s) = paint(style, stroke).or_else(||(simple&&style==el).then(||json!({"kind":"SolidColor","color":"#000000","alpha":1.,"stroke":false}))) else {
                        self.warn("跳过无法解析的矢量样式");
                        continue;
                    };
                    if s["kind"] == "BitmapFill" {
                        let fill = style
                            .descendants()
                            .find(|x| x.has_tag_name("BitmapFill"))
                            .unwrap();
                        let id = fill.attribute("bitmapPath").unwrap_or("");
                        let id = animate::library_key(id);
                        let id = id.as_ref();
                        let Some(pic) = self.pics.get(id) else {
                            self.warn("位图填充素材缺失");
                            continue;
                        };
                        s["aaStageBitmap"] = json!(self.resource(id, pic.clone())?);
                        s["clip"] = json!(fill.attribute("bitmapIsClipped") == Some("true"));
                        s["smooth"] = json!(fill.attribute("allowSmoothing") == Some("true"));
                    }
                    if stroke {
                        pad = pad.max(
                            n(&s, "weight", 1.).clamp(0., 1024.)
                                * 0.5
                                * if s["joints"] == "miter" {
                                    n(&s, "miter", 3.).clamp(1., 100.)
                                } else {
                                    1.5
                                },
                        );
                        if let Some(brush) = style.descendants().find(|&v| stroke_node(v)) {
                            let mut attrs = json!({});
                            for attr in brush.attributes() {
                                attrs[attr.name()] = json!(attr.value());
                            }
                            if matches!(
                                brush.tag_name().name(),
                                "StippleStroke" | "RaggedStroke" | "HatchedStroke"
                            ) {
                                let spacing = match brush.tag_name().name() {
                                    "HatchedStroke" => match brush.attribute("space") {
                                        Some("very close") => 1.5,
                                        Some("close") => 3.,
                                        Some("very distant") => 10.,
                                        _ => 6.,
                                    },
                                    "StippleStroke" => match brush.attribute("density") {
                                        Some("very dense") => 0.5,
                                        Some("dense") => 1.,
                                        Some("very sparse") => 6.,
                                        _ => 3.,
                                    },
                                    _ => match brush.attribute("waveLength") {
                                        Some("very short") => 1.,
                                        Some("short") => 2.,
                                        Some("long") => 10.,
                                        _ => 5.,
                                    },
                                };
                                s["spacing"] =
                                    json!(num(brush, "spacing", spacing).clamp(0.5, 300.));
                                let roughness = match brush
                                    .attribute("waveHeight")
                                    .or(brush.attribute("jiggle"))
                                {
                                    Some("flat" | "none") => 0.,
                                    Some("wild") => 1.8,
                                    Some("very wavy" | "loose") => 1.,
                                    _ => 0.6,
                                };
                                let roughness = num(brush, "roughness", roughness).clamp(0., 2.);
                                s["roughness"] = json!(roughness);
                                pad = pad.max(
                                    n(&s, "weight", 1.).clamp(0.1, 1024.) * (1. + roughness * 0.5),
                                );
                            }
                            s["brushSource"] = attrs;
                            match brush.tag_name().name() {
                                "StippleStroke" | "RaggedStroke" | "HatchedStroke" => {
                                    self.warn("纹理笔刷按确定性图案近似")
                                }
                                "SolidStroke" | "DottedStroke" | "DashedStroke" => (),
                                kind => {
                                    s["brushSourceKind"] = json!(kind);
                                    s["brush"] = json!("SolidStroke");
                                    if !brush_metadata(brush) {
                                        self.warn("未知笔刷样式使用实线描边");
                                    }
                                }
                            }
                        }
                    }
                    for &Segment(a, c, d) in &lines {
                        for p in [a, c, d] {
                            x = x.min(p.x);
                            y = y.min(p.y);
                            r = r.max(p.x);
                            b = b.max(p.y)
                        }
                    }
                    s["index"] = json!(num(style, "index", 1.));
                    s["paths"] = V::Array(contours(&lines));
                    styles.push(s);
                }
            }
            if styles.is_empty() {
                return Ok(None);
            }
            let mut frame = json!({"styles":styles});
            self.morph(key, &mut frame)?;
            frames.push(frame);
        }
        for (i, pair) in frames.windows(2).enumerate() {
            if keys[i].frame.attribute("tweenType") == Some("shape")
                && !crate::render::vector::compatible(&pair[0], &pair[1])
            {
                self.warn("形状补间的轮廓或样式不对应，保持到下一关键帧");
            } else if keys[i].frame.attribute("tweenType") == Some("shape")
                && pair[0]["useSegments"] != true
                && arr(&pair[0], "styles")
                    .iter()
                    .zip(arr(&pair[1], "styles"))
                    .any(|(a, b)| arr(a, "paths").len() != arr(b, "paths").len())
            {
                self.warn("缺少对应段，轮廓分裂或合并采用中心收放近似");
            }
        }
        let w = (r - x + 2. * pad).max(1.);
        let h = (b - y + 2. * pad).max(1.);
        o["width"] = json!(w);
        o["height"] = json!(h);
        o["aaVector"] = json!({"x":x-pad,"y":y-pad,"w":w,"h":h,"frames":frames});
        Ok(Some([(x + r) * 0.5, (y + b) * 0.5]))
    }
}

pub(super) fn guide(key: &Key, start: [f32; 2], end: [f32; 2]) -> Option<Vec<V>> {
    let layer = key.frame.parent()?.parent()?;
    let index = layer.attribute("parentLayerIndex")?.parse::<usize>().ok()?;
    let guide = layer
        .parent()?
        .children()
        .filter(|l| l.has_tag_name("DOMLayer"))
        .nth(index)?;
    if guide.attribute("layerType") != Some("guide") {
        return None;
    }
    let frame = child(guide, "frames")?.children().find(|f| {
        let i = num(*f, "index", 0.) as u32;
        f.has_tag_name("DOMFrame")
            && i <= key.at
            && key.at < i.saturating_add(num(*f, "duration", 1.) as u32)
    })?;

    let mut lines = vec![];
    for shape in frame.descendants().filter(|s| s.has_tag_name("DOMShape")) {
        let transform = element_matrix(shape).unwrap_or_else(|| {
            shape
                .ancestors()
                .skip(1)
                .take_while(|n| !n.has_tag_name("DOMFrame"))
                .filter(|n| n.has_tag_name("DOMGroup"))
                .fold(ID, |nested, group| matrix(group).mul(nested))
        });
        for mut line in segments(shape).unwrap_or_default() {
            if lines.len() >= 2048 {
                return None;
            }
            for p in [&mut line.0, &mut line.1, &mut line.2] {
                let [x, y] = transform.xy(p.x, p.y);
                *p = Point::new(x, y);
            }
            lines.push(line);
        }
    }
    routes(&lines, start, end)
}

// Walk the undirected endpoint graph. Rank reachable destinations by the two
// registration points, then by arc length. Retain alternate routes for editing.
fn routes(lines: &[Segment], start: [f32; 2], end: [f32; 2]) -> Option<Vec<V>> {
    let id = |p: Point| ((p.x * 1024.).round() as i64, (p.y * 1024.).round() as i64);
    let mut graph = BTreeMap::<_, Vec<Segment>>::new();
    for &Segment(a, c, b) in lines {
        graph.entry(id(a)).or_default().push(Segment(a, c, b));
        graph.entry(id(b)).or_default().push(Segment(b, c, a));
    }
    let distance = |p: Point, q: [f32; 2]| (p.x - q[0]).hypot(p.y - q[1]);
    let mut roots = graph.values().map(|list| list[0].0).collect::<Vec<_>>();
    roots.sort_by(|a, b| distance(*a, start).total_cmp(&distance(*b, start)));
    let mut seen = BTreeSet::new();
    let mut choices = vec![];
    let mut work = 0;
    for root in roots {
        if seen.contains(&id(root)) {
            continue;
        }
        let mut stack = vec![(root, 0usize, 0f32)];
        let mut active = BTreeSet::new();
        let mut path = vec![];
        while let Some(&(node, index, length)) = stack.last() {
            work += 1;
            if work > 16384 || choices.len() >= 64 {
                break;
            }
            let edges = &graph[&id(node)];
            active.insert(id(node));
            seen.insert(id(node));
            if index == edges.len() {
                active.remove(&id(node));
                stack.pop();
                path.pop();
                continue;
            }
            stack.last_mut()?.1 += 1;
            let line = edges[index];
            let Segment(a, c, b) = line;
            let looped = id(b) == id(root) && path.len() > 1;
            if active.contains(&id(b)) && !looped {
                continue;
            }
            let length = length + distance(a, [c.x, c.y]) + distance(c, [b.x, b.y]);
            path.push(line);
            let score = distance(root, start) + distance(b, end);
            if graph[&id(b)].len() == 1 || looped || distance(b, end) < 0.05 {
                choices.push((score, length, path.clone()));
            }
            if looped {
                path.pop();
            } else {
                stack.push((b, 0, length));
            }
        }
        if work > 16384 || choices.len() >= 64 {
            break;
        }
    }
    choices.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut result = vec![];
    for (_, _, route) in choices.into_iter().take(8) {
        if let Some(p) = contours(&route).into_iter().next() {
            result.push(p);
        }
    }
    (!result.is_empty()).then_some(result)
}

#[cfg(test)]
mod primitive_tests {
    use super::*;
    fn paths(xml: &str) -> Vec<V> {
        let doc = roxmltree::Document::parse(xml).unwrap();
        contours(&primitive(doc.root_element()))
    }
    #[test]
    fn arc_seams_holes_and_independent_radii() {
        let rect = paths(
            "<DOMRectangleObject width='80' height='40' topLeftRadius='4' topRightRadius='10' bottomRightRadius='6' bottomLeftRadius='0'/>",
        );
        assert_eq!(rect.len(), 1);
        assert_eq!(rect[0]["closed"], true);
        assert_eq!(rect[0]["points"][0]["x"], 4.);
        assert_eq!(rect[0]["points"][1]["x"], 70.);
        let sector = paths(
            "<DOMOvalObject width='80' height='40' startAngle='315' endAngle='45' innerRadius='50'/>",
        );
        assert_eq!(sector.len(), 1);
        assert_eq!(sector[0]["closed"], true);
        assert_eq!(arr(&sector[0], "points").len(), 11);
        let ring = paths("<DOMOvalObject width='80' height='40' innerRadius='50'/>");
        assert_eq!(ring.len(), 2);
        assert!(ring.iter().all(|p| p["closed"] == true));
        let open = paths("<DOMOvalObject width='80' height='40' endAngle='90' closePath='false'/>");
        assert_eq!(open[0]["closed"], false);
    }
}
