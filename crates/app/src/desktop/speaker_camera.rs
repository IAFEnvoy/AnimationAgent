//! Local, reversible camera suggestions. Authored camera actions always win.
use super::*;
const TAG: &str = "aaSpeakerFollow";
#[derive(Clone)]
struct Settings {
    zoom: f32,
    entry: f32,
    offset: f32,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            zoom: 1.25,
            entry: 250.,
            offset: 0.,
        }
    }
}
fn generated(a: &V) -> bool {
    a["type"] == "camera_follow" && a[TAG] == true
}
fn target<'a>(objects: &[V], block: &'a V) -> Option<&'a str> {
    let speaker = st(block, "instanceId");
    if block["type"] != "dialogue"
        || speaker.is_empty()
        || !objects.iter().any(|v| v["id"] == speaker)
        || (!block["actions"].is_null() && !block["actions"].is_array())
        || arr(block, "actions")
            .iter()
            .any(|a| !generated(a) && st(a, "type").starts_with("camera_"))
    {
        return None;
    }
    Some(speaker)
}
fn edit(scene: &mut V, settings: Option<&Settings>) {
    let objects = arr(&scene["setup"], "objects")
        .iter()
        .map(|o| json!({"id":o["id"]}))
        .collect::<Vec<_>>();
    let Some(script) = scene["script"].as_array_mut() else {
        return;
    };
    for b in script {
        if let Some(actions) = b["actions"].as_array_mut() {
            actions.retain(|a| !generated(a));
        }
        let Some(s) = settings else { continue };
        let Some(speaker) = target(&objects, b).map(str::to_owned) else {
            continue;
        };
        if arr(b, "actions").is_empty() {
            b["aaSlotVersion"] = json!(2);
        }
        let span = slots(b).len().saturating_sub(1).max(1);
        let entry = s.entry.min(duration(b) * 0.5);
        push(
            b,
            "actions",
            json!({"id":uid(),"type":"camera_follow","aaSpeakerFollow":true,"target":"camera","category":"duration","slotIndex":0,"slotSpan":span,"params":{"followTarget":speaker,"zoom":s.zoom,"smoothEntry":entry>0.,"smoothEntryDuration":entry,"offsetY":s.offset}}),
        );
    }
}
pub(super) fn show(ui: &mut Ui, doc: &mut Document) {
    let key = ui.make_persistent_id("speaker-camera");
    let mut s = ui.data(|d| d.get_temp::<Settings>(key)).unwrap_or_default();
    ui.label("镜头随台词中的人物移动。跳过旁白、缺失人物和已有手工镜头的台词。");
    ui.add(e::Slider::new(&mut s.zoom, 0.5..=3.).text("缩放"));
    ui.add(e::Slider::new(&mut s.entry, 0.0..=1500.).text("过渡 ms"));
    ui.add(e::Slider::new(&mut s.offset, -1000.0..=1000.).text("垂直偏移"));
    let blocks = arr(doc.scene(), "script");
    let count = blocks
        .iter()
        .filter(|b| target(doc.objs(), b).is_some())
        .count();
    let old = blocks
        .iter()
        .flat_map(|b| arr(b, "actions"))
        .filter(|a| generated(a))
        .count();
    ui.weak(format!(
        "本场可跟随 {count} 句 · 已有 {old} 个自动镜头。更新将覆盖对这些自动镜头的手动调整。"
    ));
    e::ScrollArea::vertical().max_height(155.).show(ui, |ui| {
        for (i, b) in blocks.iter().enumerate() {
            if let Some(id) = target(doc.objs(), b) {
                let name = doc
                    .objs()
                    .iter()
                    .find(|o| o["id"] == id)
                    .map(|o| st(o, "name"))
                    .filter(|v| !v.is_empty())
                    .unwrap_or(id);
                ui.add(e::Label::new(format!("{} · {name}　{}", i + 1, st(b, "text"))).truncate());
            }
        }
    });
    let add = ui
        .add_enabled(count > 0, e::Button::new("生成 / 更新本场跟随镜头"))
        .clicked();
    let clear = ui
        .add_enabled(old > 0, e::Button::new("清除本场自动镜头"))
        .clicked();
    if (add || clear)
        && crate::dialog::confirm(
            "台词自动运镜",
            if add {
                "更新本场自动跟随镜头？保留手工镜头。"
            } else {
                "只删除本工具生成的跟随镜头？"
            },
        )
    {
        edit(doc.scene_mut(), add.then_some(&s));
    }
    ui.data_mut(|d| d.insert_temp(key, s));
}
#[test]
fn follow_is_selective_repeatable_and_removable() {
    let mut v = json!({"setup":{"objects":[{"id":"hero"}]},"script":[{"type":"dialogue","instanceId":"hero","text":"一句话"},{"type":"dialogue","instanceId":"other"},{"type":"dialogue","instanceId":"hero","actions":[{"type":"camera_cut"}]}]});
    let protected = v["script"][2].clone();
    for _ in 0..2 {
        edit(&mut v, Some(&Settings::default()));
        assert_eq!(arr(&v["script"][0], "actions").len(), 1);
        assert_eq!(
            v["script"][0]["actions"][0]["params"]["followTarget"],
            "hero"
        );
        assert!(v["script"][1]["actions"].is_null());
        assert_eq!(v["script"][2], protected);
    }
    edit(&mut v, None);
    assert!(arr(&v["script"][0], "actions").is_empty());
    assert_eq!(v["script"][2], protected);
}
