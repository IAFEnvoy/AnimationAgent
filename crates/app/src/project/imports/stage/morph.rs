use super::*;
// Morph coordinates are stored in units of 256 twips, unlike Edge coordinates.
fn coord(s: &str) -> Option<f32> {
    let value = if let Some(hex) = s.strip_prefix('#') {
        let (whole, frac) = hex.split_once('.').unwrap_or((hex, ""));
        if whole.len() > 6 || frac.len() > 2 {
            return None;
        }
        let x = i32::from_str_radix(whole, 16).ok()?;
        let signed = if x >= 0x800000 { x - 0x1000000 } else { x };
        let f = if frac.is_empty() {
            0.
        } else {
            u32::from_str_radix(frac, 16).ok()? as f32 / 16f32.powi(frac.len() as i32)
        };
        (signed as f32 + f) * 256.
    } else {
        s.parse().ok()?
    };
    (value.abs() < 1e8).then_some(value / 20.)
}
fn pair(node: Node, key: &str) -> Option<[f32; 2]> {
    let mut parts = node
        .attribute(key)?
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty());
    Some([coord(parts.next()?)?, coord(parts.next()?)?])
}
fn outline(seg: Node, side: &str) -> Option<V> {
    let first = pair(seg, &format!("startPoint{side}"))?;
    let mut last = first;
    let mut pts = vec![json!({"x":first[0],"y":first[1]})];
    for curve in seg.children().filter(|c| c.has_tag_name("MorphCurves")) {
        let end = pair(curve, &format!("anchorPoint{side}")).unwrap_or(last);
        let mid = [(last[0] + end[0]) / 2., (last[1] + end[1]) / 2.];
        let ctrl = if curve.attribute("isLine") == Some("true") {
            mid
        } else {
            pair(curve, &format!("controlPoint{side}")).unwrap_or(mid)
        };
        pts.push(json!({"x":end[0],"y":end[1],"cx":ctrl[0],"cy":ctrl[1]}));
        last = end;
    }
    (pts.len() > 1).then(|| json!({"points":pts,"closed":first==last}))
}
impl Builder<'_> {
    pub(super) fn morph(&mut self, key: &Key, frame: &mut V) -> Result<()> {
        if key.frame.attribute("tweenType") != Some("shape") {
            return Ok(());
        }
        let Some(m) = key
            .frame
            .descendants()
            .find(|c| c.has_tag_name("MorphShape"))
        else {
            return Ok(());
        };
        let mut hints = vec![];
        let mut segments = vec![];
        for node in m.descendants() {
            if node.has_tag_name("MorphHint") {
                self.spend(1)?;
                if let (Some([x, y]), Some([u, v])) =
                    (pair(node, "startPoint"), pair(node, "endPoint"))
                {
                    hints.push(
                        json!({"key":num(node,"key",hints.len() as f32),"x":x,"y":y,"u":u,"v":v}),
                    );
                } else {
                    self.warn("未能解析部分形状提示点");
                }
            }
            if node.has_tag_name("MorphSegment") {
                self.spend(node.children().count() + 1)?;
                if let (Some(a), Some(b)) = (outline(node, "A"), outline(node, "B")) {
                    segments.push(json!({"a":a,"b":b,"fill1":num(node,"fillIndex1",-1.),"fill2":num(node,"fillIndex2",-1.),"stroke1":num(node,"strokeIndex1",-1.),"stroke2":num(node,"strokeIndex2",-1.)}));
                } else {
                    self.warn("形状对应段缺少起点或曲线");
                }
            }
        }
        frame["mapping"] = json!(m.attribute("mappingType").unwrap_or("distributive"));
        if !hints.is_empty() {
            frame["hints"] = V::Array(hints);
        }
        if !segments.is_empty() {
            frame["segments"] = V::Array(segments);
            frame["useSegments"] = json!(true);
        }
        Ok(())
    }
}
