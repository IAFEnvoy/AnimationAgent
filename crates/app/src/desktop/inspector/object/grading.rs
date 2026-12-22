use super::*;

pub(super) fn panel(ui: &mut Ui, o: &mut V) {
    section(ui, "实例调色", false, |ui| {
        let mut g = o["aaColorGrade"].clone();
        if !g.is_object() {
            g = json!({});
        }
        let before = g.clone();
        ui.horizontal_wrapped(|ui| {
            check(ui, &mut g, "enabled", "启用", true);
            for (label, preset) in [
                ("原色", json!({})),
                ("黑白", json!({"saturation":0})),
                ("鲜艳", json!({"contrast":1.1,"saturation":1.35})),
                (
                    "暖阳",
                    json!({"brightness":0.04,"temperature":0.09,"saturation":1.1}),
                ),
                (
                    "冷调",
                    json!({"temperature":-0.08,"contrast":1.08,"saturation":0.85}),
                ),
                (
                    "褪色",
                    json!({"contrast":0.78,"brightness":0.05,"saturation":0.7}),
                ),
            ] {
                if ui.small_button(label).clicked() {
                    g = preset;
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            num(ui, &mut g, "brightness", "亮度", 0., -1., 1., 0.01);
            num(ui, &mut g, "contrast", "对比度", 1., 0., 2., 0.01);
            num(ui, &mut g, "saturation", "饱和度", 1., 0., 2., 0.01);
            num(ui, &mut g, "temperature", "色温", 0., -0.5, 0.5, 0.005);
        });
        if g != before {
            if g == json!({}) {
                o.as_object_mut().unwrap().remove("aaColorGrade");
            } else {
                o["aaColorGrade"] = g;
            }
        }
    });
    section(ui, "绿蓝幕抠图", false, |ui| {
        let mut k = o["aaChromaKey"].clone();
        if !k.is_object() {
            k = json!({"screen":"off"});
        }
        let before = k.clone();
        choice(
            ui,
            &mut k,
            "screen",
            "幕布",
            &[("off", "关闭"), ("green", "绿幕"), ("blue", "蓝幕")],
        );
        if matches!(st(&k, "screen"), "green" | "blue") {
            ui.horizontal_wrapped(|ui| {
                num(ui, &mut k, "threshold", "阈值", 0.25, 0.001, 1., 0.005);
                num(ui, &mut k, "softness", "柔边", 0.1, 0.001, 1., 0.005);
                num(ui, &mut k, "spill", "溢色抑制", 0.5, 0., 1., 0.01);
                if ui.small_button("重置参数").clicked() {
                    k = json!({"screen":k["screen"]});
                }
            });
            ui.weak("先抠图再调色。降低阈值可去除更多背景。");
        }
        if k != before {
            o["aaChromaKey"] = k;
        }
    });
}
