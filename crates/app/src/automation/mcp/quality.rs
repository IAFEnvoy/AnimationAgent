use super::*;
use crate::timeline::{arr, duration, length, st};

// Layout samples are deliberately bounded. They are not a rendering verdict.
pub(super) fn check(s: &V, args: &V) -> Result<V> {
    check_revision(s, args)?;
    let end = length(s);
    ensure!(end.is_finite(), "场景时长无效");
    let mut issues = Vec::new();
    let mut count = 0;
    let mut warn = |issue: V| {
        count += 1;
        if issues.len() < 40 {
            issues.push(issue);
        }
    };
    let mut start = 0.;
    for (i, b) in arr(s, "script").iter().enumerate() {
        let ms = duration(b);
        if b["type"] != "action"
            && st(b, "text").chars().filter(|c| !c.is_whitespace()).count() as f32 > ms * 0.012
        {
            warn(
                json!({"code":"fast_speech","time_ms":start,"location":format!("/script/{i}"),"message":"台词或旁白超过每秒 12 字，请复核时长"}),
            );
        }
        start += ms;
    }
    let revision = version(s);
    let mut outside = std::collections::BTreeSet::new();
    for i in 0..=8 {
        let time = end * (i as f32 / 8.);
        let frame = feedback::scene(
            s,
            &json!({"scene":s["id"],"revision":revision,"mode":"performance","time_ms":time}),
        )?;
        for obj in arr(&frame, "objects") {
            let quad = arr(obj, "quad");
            if (0..2).any(|axis| {
                quad.iter()
                    .all(|p| p[axis].as_f64().is_some_and(|n| n < 0.))
                    || quad
                        .iter()
                        .all(|p| p[axis].as_f64().is_some_and(|n| n > 1.))
            }) && outside.insert(st(obj, "id").to_owned())
            {
                warn(
                    json!({"code":"outside_camera","object":obj["id"],"time_ms":time,"message":"采样时对象完全在镜头外，请确认是否为有意出入画"}),
                );
            }
        }
    }
    Ok(
        json!({"scene":s["id"],"revision":revision,"duration_ms":end,"layout_samples":9,"warnings":count,"truncated":count>issues.len(),"issues":issues}),
    )
}

pub(crate) fn preview(old: &V, new: &V) -> Result<V> {
    let args = json!({"scene":old["id"],"revision":version(new)});
    let mut changes = Vec::new();
    diff(Some(old), Some(new), "", &mut changes);
    let truncated = changes.len() > 64;
    changes.truncate(64);
    Ok(
        json!({"scene":old["id"],"revision":version(old),"changes":changes,"truncated":truncated,"quality":check(new,&args)?}),
    )
}

fn diff(a: Option<&V>, b: Option<&V>, path: &str, out: &mut Vec<String>) {
    if out.len() > 64 || a == b {
        return;
    }
    match (a, b) {
        (Some(V::Object(x)), Some(V::Object(y))) => {
            for k in x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))) {
                diff(
                    x.get(k),
                    y.get(k),
                    &format!("{path}/{}", k.replace('~', "~0").replace('/', "~1")),
                    out,
                );
                if out.len() > 64 {
                    break;
                }
            }
        }
        (Some(V::Array(x)), Some(V::Array(y))) => {
            for i in 0..x.len().max(y.len()) {
                diff(x.get(i), y.get(i), &format!("{path}/{i}"), out);
                if out.len() > 64 {
                    break;
                }
            }
        }
        _ => {
            let label = |v: Option<&V>| {
                let text = v.map_or_else(|| "∅".to_owned(), V::to_string);
                if text.chars().count() > 140 {
                    format!("{}…", text.chars().take(140).collect::<String>())
                } else {
                    text
                }
            };
            out.push(format!("{path}：{} → {}", label(a), label(b)));
        }
    }
}
