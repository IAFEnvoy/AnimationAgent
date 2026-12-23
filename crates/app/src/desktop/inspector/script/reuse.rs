use super::*;
fn key() -> egui::Id {
    egui::Id::unique("inspector-action-template")
}
pub(super) fn copy(ui: &mut Ui, a: &V) {
    if matches!(
        st(a, "type"),
        "set_transform" | "tween_transform" | "set_visual"
    ) && ui.small_button("复制动作").clicked()
    {
        ui.data_mut(|m| m.insert_temp(key(), a.clone()));
    }
}
fn instantiate(mut a: V, target: &str, start: usize, end: usize) -> V {
    a["id"] = json!(uid());
    a["target"] = json!(target);
    a["slotIndex"] = json!(start);
    a["slotSpan"] = json!((n(&a, "slotSpan", 1.) as usize).clamp(1, end - start));
    a.as_object_mut().unwrap().remove("aaCharacter");
    a
}
pub(super) fn paste(ui: &mut Ui, b: &mut V, obj: Option<&V>, slot: usize, end: usize) {
    let Some(a) = ui.data(|m| m.get_temp::<V>(key())) else {
        return;
    };
    let label = format!(
        "粘贴 {} → {} · 槽 {}",
        st(&a, "type"),
        obj.map_or("请选择对象", |o| st(o, "name")),
        slot
    );
    if ui
        .add_enabled(obj.is_some() && slot < end, egui::Button::new(label))
        .on_hover_text("追加动作，保留原参数，移除触发字绑定，跨度裁至片段末尾")
        .clicked()
    {
        if arr(b, "actions").is_empty() {
            b["aaSlotVersion"] = json!(2);
        }
        push(
            b,
            "actions",
            instantiate(a, st(obj.unwrap(), "id"), slot, end),
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reuse_retargets_and_trims() {
        let a = json!({"id":"old","target":"source","slotIndex":0,"slotSpan":9,"aaCharacter":1,"params":{"x":7},"easing":"linear"});
        let b = instantiate(a.clone(), "dest", 3, 5);
        assert_ne!(a["id"], b["id"]);
        assert_eq!(b["target"], "dest");
        assert_eq!(b["slotIndex"], 3);
        assert_eq!(b["slotSpan"], 2);
        assert!(b.get("aaCharacter").is_none());
        assert_eq!(a["params"], b["params"]);
        assert_eq!(b["easing"], "linear");
    }
}
