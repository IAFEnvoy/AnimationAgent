use super::*;

pub fn style(raw: &V) -> V {
    let mut v = json!({"enabled":true,"fontFamily":"","fontSize":44,"fontWeight":"bold","color":"#ffffff","stroke":"#101019","strokeThickness":3,"dropShadow":false,"dropShadowColor":"#000000","margin":5});
    for (key, val) in v.as_object_mut().unwrap() {
        if !raw[key].is_null() {
            *val = raw[key].clone();
        }
    }
    v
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
    let spans: Vec<_> = arr(data, "speechSegments")
        .iter()
        .filter_map(|s| {
            let a = n(s, "startMs", 0.).max(0.);
            let z = n(s, "endMs", 0.).min(d);
            (z > a).then_some((a, z))
        })
        .collect();
    let slots = slots(b);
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
pub fn at(b: &V, data: &V, local: f32) -> String {
    cues(b, data)
        .iter()
        .find(|c| n(c, "startMs", 0.) <= local && local < n(c, "endMs", 0.))
        .map(|c| st(c, "text").to_owned())
        .unwrap_or_default()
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
    let scale = w.min(h) as f32 / 819.;
    let dw = w as f32 / scale;
    let dh = h as f32 / scale;
    let width = (dw * 0.90).min(4096.).floor();
    let margin = n(&v, "margin", 5.).clamp(0., 60.) / 100.;
    let mut size = n(&v, "fontSize", 44.).clamp(12., 110.);
    let lines = loop {
        let cols = ((width - 30.) / (size * 1.1)).floor().max(1.) as usize;
        let rows = text
            .split('\n')
            .map(|l| l.chars().count().max(1).div_ceil(cols))
            .sum::<usize>();
        if rows <= 3 || size <= 12. {
            break rows;
        }
        size = (size - 2.).max(12.);
    };
    let height = (size * 1.3 * lines as f32 + 26.).ceil().min(dh * 0.39);
    v["fontSize"] = json!(size);
    v["width"] = json!(width);
    v["height"] = json!(height.floor());
    v["type"] = json!("text");
    v["id"] = json!("_subtitle");
    v["content"] = json!(text);
    (v, dw, dh, 0.5 - margin - height / (2. * dh))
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
