use super::*;
use crate::timeline::n;
fn shift(v: &mut V, delta: [f32; 2]) {
    for (axis, amount) in ["x", "y"].into_iter().zip(delta) {
        if let Some(value) = v[axis].as_f64() {
            v[axis] = json!(value + f64::from(amount));
        }
    }
}
pub(super) fn migrate_coordinates(scene: &mut V) {
    let mut offsets = std::collections::HashMap::new();
    if let Some(objects) = scene
        .get_mut("setup")
        .and_then(|s| s.get_mut("objects"))
        .and_then(V::as_array_mut)
    {
        for o in objects
            .iter_mut()
            .filter(|o| matches!(st(o, "type"), "prop" | "background"))
        {
            let delta = [
                n(o, "width", 0.) * n(o, "scaleX", 1.) / 2.,
                n(o, "height", 0.) * n(o, "scaleY", 1.) / 2.,
            ];
            shift(o, delta);
            if let Ok(key) = id(o) {
                offsets.insert(key.to_owned(), delta);
            }
        }
    }
    for b in scene
        .get_mut("script")
        .and_then(V::as_array_mut)
        .into_iter()
        .flatten()
    {
        for a in b
            .get_mut("actions")
            .and_then(V::as_array_mut)
            .into_iter()
            .flatten()
        {
            if matches!(st(a, "type"), "set_transform" | "tween_transform")
                && a["target"] != "camera"
                && let Some(delta) = offsets.get(st(a, "target"))
                && let Some(params) = a.get_mut("params")
            {
                shift(params, *delta);
            }
        }
    }
}
#[test]
fn v1_legacy_table_and_sparse_actions_roundtrip() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("legacy.anime");
    let scene = json!({"id":"s","setup":{"objects":[{"id":"p","type":"prop","x":10,"y":20,"width":40,"height":50,"scaleX":2},{"id":"b","type":"background","x":0,"width":32},{"type":"camera","id":"camera","x":1}]},"script":[{"id":"a","type":"action","actions":[{"type":"tween_transform","target":"p","params":{"y":5}},{"type":"camera_cut","target":"camera","params":{"x":3}}]}]});
    let v = json!({"meta":{"version":"1.4.0"},"episodes":[{"id":"e","scenes":[]}],"screenplays":{"e":{"scenes":[scene]}}});
    fs::write(&path, v.to_string())?;
    let p = load_local(&path)?;
    let s = &p["episodes"][0]["scenes"][0];
    assert_eq!(s["setup"]["objects"][0]["x"], 50.);
    assert_eq!(s["setup"]["objects"][1]["x"], 16.);
    assert_eq!(s["script"][0]["actions"][0]["params"], json!({"y":30.}));
    assert_eq!(s["script"][0]["actions"][1]["params"]["x"], 3);
    assert_eq!(fs::read_to_string(&path)?, v.to_string());
    let copy = dir.path().join("copy.anime");
    fs::write(&copy, p.to_string())?;
    assert_eq!(load_local(&copy)?, p);
    Ok(())
}
