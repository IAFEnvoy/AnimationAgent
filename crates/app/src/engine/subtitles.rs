use super::*;

pub fn style(raw: &V) -> V {
    let mut v = json!({
        "enabled":true,"fontFamily":"","fontSize":44,"fontWeight":"bold","fontStyle":"normal",
        "color":"#ffffff","opacity":100,"letterSpacing":0,"lineGap":0,"align":"center",
        "stroke":"#101019","strokeThickness":3,"strokeOpacity":100,
        "dropShadow":false,"dropShadowColor":"#000000","shadowOpacity":85,"shadowAngle":45,
        "dropShadowDistance":4,"shadowBlur":0,"background":false,"backgroundColor":"#000000",
        "backgroundOpacity":65,"backgroundMode":"fit","radius":10,"padX":14,"padY":8,
        "widthPct":90,"anchor":"bc","margin":5,"offsetX":0,"offsetY":0,
        "maxLines":3,"wordWrap":true,"autoShrink":true
    });
    for (key, val) in v.as_object_mut().unwrap() {
        if !raw[key].is_null() {
            *val = raw[key].clone();
        }
    }
    v
}

pub fn actor_index(p: &V, s: &V, b: &V) -> Option<usize> {
    if b["type"] != "dialogue" {
        return None;
    }
    let id = crate::project::cast::speaker_actor(s, b);
    if id.is_empty() {
        return None;
    }
    arr(p, "actors").iter().position(|a| a["id"] == id)
}

// Only explicit fields override inherited values. Scene visibility is a master switch.
pub fn resolve(p: &V, s: &V, b: &V, scope: usize) -> V {
    let mut v = style(&p["meta"]["aaSubtitles"]);
    let actor = actor_index(p, s, b)
        .map(|i| &p["actors"][i])
        .unwrap_or(&V::Null);
    for layer in [s, actor, b].into_iter().take(scope) {
        for (k, val) in v.as_object_mut().unwrap() {
            if !layer["aaSubtitles"][k].is_null() {
                *val = layer["aaSubtitles"][k].clone();
            }
        }
    }
    if scope > 1 && s["aaSubtitles"]["enabled"] == false {
        v["enabled"] = json!(false);
    }
    v
}

// Explicit separators never become visible text. Preserve decimal points, URLs' dots
// and closing quotes. Weak clauses are joined when only a single character precedes them.
pub(crate) fn separator(c: char) -> bool {
    matches!(
        c,
        '#' | '＃' | '|' | '｜' | '\n' | '\r' | '\u{2028}' | '\u{2029}'
    )
}
pub(super) fn automatic_slots(b: &V) -> Vec<(f32, String)> {
    let d = duration(b);
    let pad = 100f32.min(d / 3.);
    let mut parts = Vec::new();
    let mut line = String::new();
    let mut count = 0;
    let mut boundary = false;
    let mut chars = st(b, "text").chars().peekable();
    while let Some(c) = chars.next() {
        if matches!(c, '\u{feff}' | '\u{200b}' | '\u{2060}') {
            continue;
        }
        let hard = separator(c);
        let numeric = matches!(c, '.' | ',' | ':')
            && line.ends_with(|x: char| x.is_ascii_digit())
            && chars.peek().is_some_and(char::is_ascii_digit);
        let dot = c == '.'
            && line.ends_with(|x: char| x.is_ascii_alphanumeric())
            && chars.peek().is_some_and(char::is_ascii_alphanumeric);
        let strong = "。！？!?…；;.".contains(c) && !numeric && !dot;
        let weak = "，,、:：".contains(c) && !numeric;
        let tail = strong || weak || "”’」』）)]》\"".contains(c);
        if hard || (!tail && !c.is_whitespace() && (boundary || count >= 28)) || count >= 32 {
            if !line.trim().is_empty() {
                parts.push(line.trim().to_owned());
            }
            line.clear();
            count = 0;
            boundary = false;
        }
        if hard || (line.is_empty() && c.is_whitespace()) {
            continue;
        }
        if c.is_control() && c != '\t' {
            continue;
        }
        line.push(if c == '\t' { ' ' } else { c });
        count += 1;
        boundary |= strong || (weak && count >= 3);
    }
    if !line.trim().is_empty() {
        parts.push(line.trim().to_owned());
    }
    let mut out = vec![(0., String::new())];
    let total = parts
        .iter()
        .map(|p| p.encode_utf16().count())
        .sum::<usize>()
        .max(1);
    let mut elapsed = 0;
    for part in parts {
        let start = pad + (d - 2. * pad) * elapsed as f32 / total as f32;
        elapsed += part.encode_utf16().count();
        out.push((start, part));
    }
    out.extend([(d - pad, String::new()), (d, String::new())]);
    out
}

// Times are relative to the script block. Never change action slot numbering.
pub fn cues(b: &V, data: &V) -> Vec<V> {
    if b["type"] == "action" {
        return vec![];
    }
    if let Some(v) = b["aaSubtitleCues"]
        .as_array()
        .or_else(|| b["ttsConfig"]["aaAlignedCues"].as_array())
    {
        return v.clone();
    }
    let d = duration(b);
    let mut spans: Vec<_> = arr(data, "speechSegments")
        .iter()
        .filter_map(|s| {
            let a = n(s, "startMs", 0.).max(0.);
            let z = n(s, "endMs", 0.).min(d);
            (z > a).then_some((a, z))
        })
        .collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut last = 0.;
    spans.retain_mut(|(a, z)| {
        *a = a.max(last);
        if *z <= *a {
            return false;
        }
        last = *z;
        true
    });
    let slots = automatic_slots(b);
    let mut out: Vec<_> = slots
        .windows(2)
        .filter(|pair| !pair[0].1.is_empty())
        .map(|pair| json!({"text":pair[0].1,"startMs":pair[0].0,"endMs":pair[1].0}))
        .collect();
    if spans.is_empty() || out.is_empty() {
        return out;
    }
    if spans.len() == out.len() {
        for (cue, (start, end)) in out.iter_mut().zip(spans) {
            cue["startMs"] = json!(start);
            cue["endMs"] = json!(end);
        }
        return out;
    }
    // Distribute text over voiced time, snapping nearby punctuation to pauses.
    let total: f32 = spans.iter().map(|(a, z)| z - a).sum();
    let weight = |v: &V| st(v, "text").chars().count() as f32;
    let count = out.iter().map(weight).sum::<f32>();
    let mut used = 0.;
    let mut i = 0;
    let mut offset = 0.;
    let mut start = spans[0].0;
    let len = out.len();
    let weights = out.iter().map(weight).collect::<Vec<_>>();
    for (j, cue) in out.iter_mut().enumerate() {
        let share = weight(cue);
        used += share;
        let target = total * used / count;
        while i + 1 < spans.len() && offset + spans[i].1 - spans[i].0 < target {
            offset += spans[i].1 - spans[i].0;
            i += 1;
        }
        let (a, z) = spans[i];
        let boundary = (a + target - offset).clamp(a, z);
        let tolerance = (total / count * share * 0.35).min(350.);
        let (end, next) = if j + 1 == len {
            (z, z)
        } else if i > 0 && boundary - a <= tolerance && spans[i - 1].1 > start {
            (spans[i - 1].1, a)
        } else if i + 1 < spans.len()
            && z - boundary <= tolerance
            && z > start
            && z - boundary < total / count * weights[j + 1] * 0.35
        {
            (z, spans[i + 1].0)
        } else {
            (boundary, boundary)
        };
        cue["startMs"] = json!(start);
        cue["endMs"] = json!(end);
        start = next;
    }
    out
}
pub fn sample(b: &V, data: &V, local: f32) -> (String, f32) {
    cues(b, data)
        .into_iter()
        .find(|c| n(c, "startMs", 0.) <= local && local < n(c, "endMs", 0.))
        .map(|c| {
            let start = n(&c, "startMs", 0.);
            let end = n(&c, "endMs", 0.);
            (st(&c, "text").to_owned(), (local - start) / (end - start))
        })
        .unwrap_or_default()
}
#[cfg(test)]
pub fn at(b: &V, data: &V, local: f32) -> String {
    sample(b, data, local).0
}
// Offset is in UTF-8 bytes, only used for this frame, never in SRT text.
pub fn highlight(b: &V, text: &str, local: f32) -> Option<usize> {
    let cfg = &b["ttsConfig"];
    if cfg["aaHighlight"] != true {
        return None;
    }
    let mut offset = 0;
    let marks = arr(cfg, "aaCharacters");
    let from = if text == st(b, "text") {
        0.
    } else {
        b["aaSubtitleCues"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_else(|| arr(cfg, "aaAlignedCues"))
            .iter()
            .find(|c| {
                st(c, "text") == text && n(c, "startMs", 0.) <= local && local < n(c, "endMs", 0.)
            })
            .map(|c| n(c, "startMs", 0.))?
    };
    for mark in &marks[marks.partition_point(|m| n(m, "startMs", 0.) < from)..] {
        let glyph = st(mark, "text");
        if glyph.is_empty() {
            break;
        }
        let start = offset + text[offset..].find(glyph)?;
        offset = start + glyph.len();
        if n(mark, "startMs", 0.) <= local && local < n(mark, "endMs", 0.) {
            return Some(start);
        }
    }
    None
}

// Work in a short-edge design space so portrait and landscape use the same scale.
pub fn layout(raw: &V, text: &str, w: u32, h: u32) -> (V, f32, f32, f32) {
    let mut v = style(raw);
    if raw["_highlight"].is_u64() {
        v["_highlight"] = raw["_highlight"].clone();
    }
    let scale = (w.min(h).max(1) as f32 / 819.).max(w.max(h) as f32 / 4096.);
    let dw = (w as f32 / scale).max(1.);
    let dh = (h as f32 / scale).max(1.);
    let width = (dw * n(&v, "widthPct", 90.).clamp(10., 100.) / 100.)
        .floor()
        .max(1.);
    let margin = n(&v, "margin", 5.).clamp(0., 60.) / 100.;
    let full = v["background"] == true && v["backgroundMode"] == "full";
    let inset = n(&v, "padX", 14.).clamp(0., 80.).min(width * 0.35);
    let pad = n(&v, "padY", 8.).clamp(0., 60.);
    let inner = (width - 2. * inset).max(1.);
    let (size, line, total) = crate::render::caption_metrics(&v, text, inner);
    let capacity = (n(&v, "maxLines", 3.).clamp(1., 8.) as usize)
        .min(((dh - 2. * pad) / line).floor().max(1.) as usize);
    let rows = total.min(capacity);
    let pages = total.div_ceil(capacity);
    if pages > 1 {
        let page = ((n(raw, "_progress", 0.).clamp(0., 1.) * pages as f32) as usize).min(pages - 1);
        v["_skipRows"] = json!(page * capacity);
    }
    v["_rows"] = json!(rows);
    let height = (rows as f32 * line + 2. * pad).ceil().min(dh).max(1.);
    let anchor = st(&v, "anchor").as_bytes();
    let x = match anchor.get(1) {
        Some(b'l') => -0.5 + width / (2. * dw),
        Some(b'r') => 0.5 - width / (2. * dw),
        _ => 0.,
    };
    let y = match anchor.first() {
        Some(b't') => -0.5 + margin + height / (2. * dh),
        Some(b'm') => 0.,
        _ => 0.5 - margin - height / (2. * dh),
    };
    let x = (x + n(&v, "offsetX", 0.) / 100.).clamp(-0.5, 0.5);
    let mut y = (y + n(&v, "offsetY", 0.) / 100.).clamp(-0.5, 0.5);
    let reserve = n(raw, "_bottomReserve", 0.).clamp(0., 0.25);
    let mut dh_out = dh;
    if reserve > 0. {
        let bottom = 0.5 - reserve - 0.015;
        let half = (height / (2. * dh)).min((1. - reserve - 0.03) / 2.);
        dh_out = height / (2. * half);
        y = y.min(bottom - half);
    }
    v["fontSize"] = json!(size);
    v["lineHeight"] = json!(line);
    v["_inner"] = json!(inner);
    v["_inset"] = json!(if full {
        (0.5 + x) * dw - inner / 2.
    } else {
        inset
    });
    v["_center"] = json!(if full { 0. } else { x });
    v["width"] = json!(if full { dw.floor().max(1.) } else { width });
    v["height"] = json!(height.floor());
    v["type"] = json!("text");
    v["id"] = json!("_subtitle");
    v["content"] = json!(text);
    (v, dw, dh_out, y)
}

#[test]
fn speech_pauses_and_manual_override() {
    let mut b = json!({"type":"dialogue","text":"你好，世界！","ttsConfig":{"duration":2000}});
    let data = json!({"speechSegments":[{"startMs":120,"endMs":410},{"startMs":910,"endMs":1830}]});
    assert_eq!(at(&b, &data, 119.), "");
    assert_eq!(at(&b, &data, 120.), "你好，");
    assert_eq!(at(&b, &data, 410.), "");
    assert_eq!(at(&b, &data, 910.), "世界！");
    assert_eq!(at(&b, &data, 1830.), "");
    let original = slots(&b);
    b["aaSubtitleCues"] = json!([{"startMs":15,"endMs":21,"text":"测试"}]);
    assert_eq!(at(&b, &data, 16.), "测试");
    assert_eq!(slots(&b), original);
    b["type"] = json!("action");
    assert!(cues(&b, &data).is_empty());
}
#[test]
fn estimated_and_portrait() {
    let b = json!({"type":"narration","text":"第一句。第二句。"});
    assert_eq!(at(&b, &V::Null, 200.), "第一句。");
    for (w, h) in [(1080, 1920), (1920, 1080)] {
        let (v, dw, dh, y) = layout(
            &json!({"strokeThickness":6,"fontFamily":"Arial"}),
            "横屏和竖屏测试字幕",
            w,
            h,
        );
        assert!(n(&v, "width", 0.) < dw);
        assert!(y + n(&v, "height", 0.) / dh / 2. < 0.5);
        assert_eq!(v["strokeThickness"], 6);
        assert_eq!(v["fontFamily"], "Arial");
    }
}

pub fn srt(root: &std::path::Path, scene: &V) -> String {
    fn stamp(ms: f32) -> String {
        let t = ms.round() as u64;
        format!(
            "{:02}:{:02}:{:02},{:03}",
            t / 3600000,
            t / 60000 % 60,
            t / 1000 % 60,
            t % 1000
        )
    }
    let mut base = 0.;
    let mut result = String::new();
    let mut index = 0;
    for b in arr(scene, "script") {
        let timing = speech_timing(root, b);
        for c in cues(b, timing.as_deref().unwrap_or(&V::Null)) {
            let start = base + n(&c, "startMs", 0.).max(0.);
            let end = base + n(&c, "endMs", 0.).min(duration(b));
            let text = st(&c, "text").trim();
            if start.round() >= end.round() || text.is_empty() {
                continue;
            }
            index += 1;
            result.push_str(&format!(
                "{index}\r\n{} --> {}\r\n{text}\r\n\r\n",
                stamp(start),
                stamp(end)
            ));
        }
        base += duration(b);
    }
    result
}
#[test]
fn srt_includes_action_offset() {
    let scene = json!({"script":[{"type":"action","duration":1500},{"text":"测试"}]});
    assert_eq!(
        srt(std::path::Path::new("."), &scene),
        "1\r\n00:00:01,600 --> 00:00:01,900\r\n测试\r\n\r\n"
    );
}

#[test]
fn clean_breaks_keep_numeric_text_and_old_action_times() {
    let mut b = json!({"text":"#＃\u{feff}你，听！\r\n｜价格3.14，时间12:30。\u{200b}#","ttsConfig":{"duration":2000}});
    let c = cues(&b, &V::Null);
    assert_eq!(
        c.iter().map(|v| st(v, "text")).collect::<Vec<_>>(),
        ["你，听！", "价格3.14，", "时间12:30。"]
    );
    assert_eq!(at(&b, &V::Null, 99.), "");
    assert_eq!(at(&b, &V::Null, 100.), "你，听！");
    assert_eq!(at(&b, &V::Null, n(&c[0], "endMs", 0.)), "价格3.14，");
    assert_eq!(at(&b, &V::Null, 1900.), "");
    b["text"] = json!("中😀".repeat(70));
    let c = cues(&b, &V::Null);
    assert_eq!(c.len(), 5);
    assert_eq!(
        c.iter().map(|v| st(v, "text")).collect::<String>(),
        st(&b, "text")
    );
    let a = json!({"slotIndex":1,"slotSpan":1});
    b["actions"] = json!([a]);
    assert_eq!(action_times(&b, &a), (100., 1900.));
    b["aaSlotVersion"] = json!(2);
    assert_eq!(action_times(&b, &a), (100., 460.));
    assert!(cues(&json!({"text":"#｜\r\n"}), &V::Null).is_empty());
}
#[test]
fn hierarchy_and_project_round_trip() -> anyhow::Result<()> {
    let mut d = crate::document::Document::open(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/stage.aaproj"),
    )?;
    d.p["meta"]["aaSubtitles"] = json!({"fontSize":52,"color":"#aabbcc"});
    d.p["meta"]["aaSubtitlePresets"] = json!([{"name":"旁白","style":{"fontSize":48}}]);
    d.p["actors"] = json!([{"id":"hero","aaSubtitles":{"color":"#00ffee"}}]);
    d.scene_mut()["aaSubtitles"] = json!({"background":true,"color":"#000000"});
    d.scene_mut()["script"] =
        json!([{"type":"dialogue","actorId":"hero","text":"主角。","aaSubtitles":{"offsetX":12}}]);
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("styles.aaproj");
    d.save_copy(&path)?;
    let d = crate::document::Document::open(&path)?;
    assert_eq!(d.p["meta"]["aaSubtitlePresets"][0]["name"], "旁白");
    let b = &d.scene()["script"][0];
    let v = resolve(&d.p, d.scene(), b, 3);
    assert_eq!(v["fontSize"], 52);
    assert_eq!(v["background"], true);
    assert_eq!(v["color"], "#00ffee");
    assert_eq!(v["offsetX"], 12);
    let s = json!({"setup":{"objects":[{"id":"obj","extraInfo":{"actorId":"hero"}}]}});
    assert_eq!(
        resolve(&d.p, &s, &json!({"type":"dialogue","instanceId":"obj"}), 3)["color"],
        "#00ffee"
    );
    assert_eq!(
        resolve(
            &d.p,
            d.scene(),
            &json!({"type":"narration","actorId":"hero"}),
            3
        )["color"],
        "#000000"
    );
    Ok(())
}
#[test]
fn layout_and_alpha_layers() {
    let raw = json!({"background":true,"backgroundMode":"full","backgroundOpacity":50,"radius":0,"anchor":"tr","widthPct":50,"offsetX":-5,"opacity":0,"strokeOpacity":0});
    let (v, dw, _, y) = layout(&raw, "测试", 1920, 1080);
    assert!(y < 0.);
    assert_eq!(n(&v, "width", 0.), dw.floor());
    let image = crate::render::text_image(&v, "测试");
    assert!(image.pixels().all(|p| p[3] == 128));
    let raw = json!({"anchor":"ml","offsetY":12,"widthPct":40,"maxLines":1,"fontSize":90,"background":true,"backgroundMode":"fit","dropShadow":true,"shadowBlur":2,"fontStyle":"italic"});
    let (v, _, _, y) = layout(&raw, "这是长句测试", 1080, 1920);
    assert!((y - 0.12).abs() < 0.001 && n(&v, "_center", 0.) < 0. && n(&v, "fontSize", 0.) < 90.);
    let image = crate::render::text_image(&v, "这是长句测试");
    assert!(image.pixels().any(|p| p[3] == 255));
    assert_eq!(image[(0, 0)][3], 0);
}

#[test]
fn overflow_pages_and_highlight_follow_time() {
    let text = "一二三四五六七八九十春夏秋冬";
    let mut raw = json!({"widthPct":20,"maxLines":1,"autoShrink":false,"fontSize":60});
    let first = layout(&raw, text, 720, 1280).0;
    raw["_progress"] = json!(0.99);
    let last = layout(&raw, text, 720, 1280).0;
    assert!(n(&last, "_skipRows", 0.) > 0.);
    let image = crate::render::text_image(&last, text);
    assert!(image.pixels().any(|p| p[3] > 0));
    assert!(image != crate::render::text_image(&first, text));
    raw["_highlight"] = json!(0);
    let lit = layout(&raw, text, 720, 1280).0;
    assert!(
        crate::render::text_image(&lit, text)
            .pixels()
            .any(|p| p.0 == [255, 204, 55, 255])
    );
}
