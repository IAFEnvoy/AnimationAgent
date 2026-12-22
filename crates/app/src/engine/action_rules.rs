use super::*;
use unicode_segmentation::UnicodeSegmentation;

pub(crate) fn visible_text(o: &V, time: f32) -> String {
    let limit = if o["revealInitialState"] == "typewriter" || o["_reveal"].is_number() {
        (n(o, "_reveal", time) * n(o, "revealSpeed", 10.) / 1000.) as usize
    } else {
        usize::MAX
    };
    let chars = st(o, "content").graphemes(true).take(limit);
    chars.collect()
}
pub(super) fn estimate_speech(b: &V) -> f32 {
    let speed = n(b, "speed", 1.);
    let cps = if speed > 0. {
        4. * speed.clamp(0.25, 3.)
    } else {
        (4. + speed).max(2.5)
    };
    let mut units = 0.;
    let mut pause = 0.;
    for ch in st(b, "text").trim().graphemes(true) {
        match ch {
            "#" | " " | "\t" => (),
            "," | "，" | "、" | ":" | "：" => pause += 140.,
            "。" | "." | "!" | "！" | "?" | "？" | ";" | "；" | "\n" | "…" => pause += 280.,
            _ => units += 1.,
        }
    }
    (units * 1000. / cps + pause).ceil()
}
pub(super) fn follow_index(p: &V, objects: &[V], key: &str) -> Option<usize> {
    if key.is_empty() {
        return None;
    }
    if let Some(i) = objects.iter().position(|o| o["id"] == key) {
        return Some(i);
    }
    let mut matches = objects.iter().enumerate().filter(|(_, o)| {
        o["alias"] == key
            || arr(p, "actors").iter().any(|a| {
                a["id"].is_string() && a["id"] == o["extraInfo"]["actorId"] && a["alias"] == key
            })
    });
    let i = matches.next()?.0;
    matches.next().is_none().then_some(i)
}
pub(super) fn tween_style(o: &mut V, q: &V, u: f32) {
    if u < 1. {
        for (key, default) in [
            ("lightIntensity", 1.),
            ("lightRadius", 500.),
            ("coneAngle", 100.),
            ("directionAngle", 0.),
            ("flicker", 0.),
            ("flickerSpeed", 0.5),
            ("softness", 0.15),
            ("holeWidth", 400.),
            ("holeHeight", 300.),
            ("holeCenterX", 0.),
            ("holeCenterY", 0.),
            ("feather", 0.),
            ("openRatio", 0.),
            ("offsetX", 0.),
            ("offsetY", 0.),
            ("letterSpacing", 0.),
            ("strokeThickness", 0.),
            ("fontSize", 48.),
        ] {
            if q[key].is_number() && o[key].is_null() {
                o[key] = json!(default);
            }
        }
        for (key, default) in [
            ("lightColor", "#ffffff"),
            ("color", "#ffffff"),
            ("baseColor", "#000000"),
            ("stroke", "#000000"),
        ] {
            if q[key].is_string() && o[key].is_null() {
                o[key] = json!(default);
            }
        }
    }
    patch(o, q, u);
}
fn slot(a: &V) -> usize {
    n(a, "slotIndex", 0.) as usize
}
pub(crate) fn execution_order(actions: &[V]) -> Vec<usize> {
    let mut slots = std::collections::BTreeMap::<usize, Vec<usize>>::new();
    for (i, a) in actions.iter().enumerate() {
        slots.entry(slot(a)).or_default().push(i);
    }
    let mut result = Vec::with_capacity(actions.len());
    for ids in slots.into_values() {
        let explicit = ids.iter().any(|&i| actions[i]["order"].is_number());
        let spawned = ids
            .iter()
            .map(|&i| &actions[i])
            .filter(|a| a["type"] == "set_scene_structure")
            .flat_map(|a| arr(&a["params"], "operations"))
            .filter(|op| op["kind"] == "group")
            .map(|op| st(op, "groupId"))
            .collect::<std::collections::HashSet<_>>();
        let mut ranked = ids
            .into_iter()
            .enumerate()
            .map(|(local, i)| {
                let a = &actions[i];
                let rank = if a["category"] == "duration" {
                    20
                } else {
                    match st(a, "type") {
                        "set_lifecycle" => 0,
                        "set_transform" if spawned.contains(st(a, "target")) => 4,
                        "set_transform" => 1,
                        "set_visual" => 2,
                        "set_scene_structure" => 3,
                        "set_composite" => 5,
                        _ => 10,
                    }
                };
                (
                    if explicit {
                        n(a, "order", local as f32)
                    } else {
                        0.
                    },
                    rank,
                    i,
                )
            })
            .collect::<Vec<_>>();
        ranked.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        result.extend(ranked.into_iter().map(|t| t.2));
    }
    result
}
pub(crate) fn camera_span(
    actions: &[V],
    kind: &str,
    category: &str,
    start: usize,
    max: usize,
) -> usize {
    let candidate = json!({"type":kind,"category":category,"slotIndex":start,"slotSpan":max});
    actions
        .iter()
        .filter(|a| camera_conflict(a, &candidate))
        .map(|a| slot(a).saturating_sub(start))
        .min()
        .unwrap_or(max)
}
pub(crate) fn camera_conflict(a: &V, b: &V) -> bool {
    let (x, y) = (st(a, "type"), st(b, "type"));
    if !x.starts_with("camera_") || !y.starts_with("camera_") {
        return false;
    }
    let end = |v: &V| {
        slot(v).saturating_add(if v["category"] == "duration" {
            n(v, "slotSpan", 1.).max(1.) as usize
        } else {
            1
        })
    };
    if slot(a) >= end(b) || slot(b) >= end(a) {
        return false;
    }
    if x == "camera_shake" || y == "camera_shake" {
        return x == y;
    }
    !matches!(
        (x, y),
        ("camera_cut", "camera_move") | ("camera_move", "camera_cut")
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn action_order_and_compatible_cameras() {
        let mut a = json!([{"type":"camera_move","category":"duration","slotSpan":2},{"type":"camera_cut"},{"type":"set_visual"},{"type":"set_transform"}]);
        assert_eq!(execution_order(a.as_array().unwrap()), [3, 2, 1, 0]);
        assert!(!camera_conflict(&a[0], &a[1]));
        a[1]["type"] = json!("camera_follow");
        assert!(camera_conflict(&a[0], &a[1]));
        a[1]["slotIndex"] = json!(2);
        assert_eq!(
            camera_span(&a.as_array().unwrap()[1..], "camera_move", "duration", 0, 8),
            2
        );
        assert_eq!(
            camera_span(
                &a.as_array().unwrap()[1..],
                "camera_follow",
                "duration",
                2,
                8
            ),
            0
        );
        assert!(!camera_conflict(&a[0], &a[1]));
        a[0]["order"] = json!(-1);
        assert_eq!(execution_order(a.as_array().unwrap()), [0, 2, 3, 1]);
    }
    #[test]
    fn nested_follow_and_hole() {
        let p = json!({"actors":[{"id":"a","alias":"hero"}]});
        let s = json!({"setup":{"camera":{"x":0,"y":0},"objects":[{"id":"g","type":"composite","x":100,"scaleX":2},{"id":"b","parentId":"g","x":10,"extraInfo":{"actorId":"a"}},{"id":"fx","type":"screen_effect","params":{"targetId":"b","offsetX":5}}]},"script":[{"type":"action","duration":1000,"actions":[{"type":"camera_follow","params":{"followTarget":"hero","offsetX":2}},{"type":"tween_transform","target":"b","category":"duration","params":{"x":30}}]}]});
        let f = evaluate(std::path::Path::new("."), &p, &s, 500., false);
        assert_eq!(f.camera["x"], 142.);
        assert_eq!(
            f.objects.iter().find(|o| o["id"] == "fx").unwrap()["params"]["holeCenterX"],
            3.
        );
    }
    #[test]
    fn follow_holds_before_next_block_and_eases_in() {
        let s = json!({"setup":{"camera":{"x":0,"zoom":1},"objects":[{"id":"b","x":80}]},"script":[{"type":"action","duration":1000,"actions":[{"type":"camera_follow","params":{"followTarget":"b","smoothEntry":true,"smoothEntryDuration":400,"zoom":3}}]},{"type":"action","duration":1000,"actions":[{"type":"set_transform","target":"b","params":{"x":500}}]}]});
        let at = |ms| evaluate(std::path::Path::new("."), &V::Null, &s, ms, false);
        assert_eq!(at(200.).camera["x"], 70.);
        assert_eq!(at(200.).camera["zoom"], 2.75);
        assert_eq!(at(1500.).objects[0]["x"], 500.);
        assert_eq!(at(1000.).camera["x"], 80.);
        assert_eq!(at(1500.).camera["x"], 80.);
    }
    #[test]
    fn sparse_tweens_speech_and_unicode() {
        let mut o = json!({});
        tween_style(
            &mut o,
            &json!({"strokeThickness":4,"lightRadius":100,"baseColor":"#ffffff"}),
            0.5,
        );
        assert_eq!(o["strokeThickness"], 2.);
        assert_eq!(o["lightRadius"], 300.);
        assert_eq!(o["baseColor"], "#808080");
        let v = json!({"content":"中👩‍🚀e\u{301}A","revealInitialState":"typewriter","writingMode":"vertical","revealSpeed":1});
        assert_eq!(visible_text(&v, 3000.), "中👩‍🚀e\u{301}");
        assert_eq!(duration(&json!({"text":"你#好，","speed":2})), 390.);
        assert_eq!(
            duration(&json!({"text":"中文","ttsConfig":{"duration":321}})),
            321.
        );
    }
}
#[test]
fn audit_same_name_animation_replaces_loop_and_group_preserves_world() {
    let s = json!({"setup":{"objects":[{"id":"g","type":"composite","x":20,"spawned":false},{"id":"p","type":"prop","x":18,"animations":{"a":{"name":"walk","tracks":[{"trackType":"frame_sequence","loop":true}]}}}]},"script":[{"type":"action","duration":500,"actions":[{"type":"set_transform","target":"p","params":{"x":50}},{"type":"set_scene_structure","params":{"operations":[{"kind":"group","groupId":"g","memberIds":["p"]}]}},{"type":"set_anim","target":"p","params":{"animations":[{"animName":"walk","loop":true},{"animName":"walk","loop":false}]}}]}]});
    for ms in [100., 500., 100.] {
        let f = evaluate(std::path::Path::new("."), &V::Null, &s, ms, false);
        let i = f.objects.iter().position(|o| o["id"] == "p").unwrap();
        let p = &f.objects[i];
        assert_eq!(world_transform(&f.objects, i).2, 50.);
        assert_eq!(p["parentId"] == "g", ms < 500.);
        assert_eq!(p["_loop"], false);
        assert_eq!(arr(p, "initialAnimations").len(), 1);
    }
}
#[test]
fn audit_tween_color_radius_and_stop_replay() {
    let s = json!({"setup":{"objects":[{"id":"l","type":"light","lightColor":"#000000","lightRadius":100},{"id":"t","type":"text","content":"A👨‍👧B","revealSpeed":4}]},"script":[{"type":"action","duration":1000,"actions":[{"type":"set_text_reveal","target":"t","params":{"action":"play"}},{"type":"tween_light","category":"duration","target":"l","params":{"lightColor":"#ffffff","lightRadius":900,"directionAngle":2}}]},{"type":"action","duration":500,"actions":[{"type":"set_text_reveal","target":"t","params":{"action":"stop"}}]},{"type":"action","duration":500,"actions":[{"type":"set_text_reveal","target":"t","params":{"action":"play"}}]}]});
    for (ms, text) in [(500., "A👨‍👧"), (1200., "A👨‍👧B"), (1501., ""), (500., "A👨‍👧")]
    {
        let f = evaluate(std::path::Path::new("."), &V::Null, &s, ms, false);
        assert_eq!(visible_text(&f.objects[1], ms), text);
        if ms == 500. {
            assert_eq!(f.objects[0]["lightColor"], "#808080");
            assert_eq!(f.objects[0]["lightRadius"], 500.);
            assert_eq!(f.objects[0]["directionAngle"], 1.);
        }
    }
}

#[test]
fn virtual_group_history_is_rebuilt_on_seek() {
    let s = json!({"setup":{"objects":[{"id":"p","type":"prop","x":35},{"id":"outer","type":"composite","x":10}]},"script":[
        {"type":"action","duration":500,"actions":[{"type":"set_scene_structure","params":{"operations":[{"kind":"group","groupId":"temp","parentId":"outer","memberIds":["p"],"autoRestoreOnBlockEnd":false}]}}]},
        {"type":"action","duration":500,"actions":[{"type":"set_scene_structure","params":{"operations":[{"kind":"ungroup","groupId":"temp"}]}}]}]});
    for ms in [100., 600., 100.] {
        let f = evaluate(std::path::Path::new("."), &V::Null, &s, ms, false);
        let i = f.objects.iter().position(|o| o["id"] == "p").unwrap();
        assert_eq!(
            f.objects[i]["parentId"],
            if ms < 500. { "temp" } else { "outer" }
        );
        assert_eq!(world_transform(&f.objects, i).2, 35.);
        assert_eq!(
            f.objects.iter().find(|o| o["id"] == "temp").unwrap()["spawned"],
            ms < 500.
        );
    }
    assert_eq!(arr(&s["setup"], "objects").len(), 2);
}
