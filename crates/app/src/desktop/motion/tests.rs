use super::{draft::*, presets::*, ruler::Ruler, *};
use crate::document::Document;

fn document() -> Document {
    let mut d = Document::default();
    d.object = "root".into();
    d.p = json!({"episodes":[{"id":"episode","scenes":[{"id":"scene","setup":{"objects":[{
        "id":"root","type":"composite","initialAnimations":[{"name":"Move"}],"animations":{"move":{
            "id":"move", "name":"Move", "duration":800, "tracks":[
                {"trackType":"transform","keyframes":[{"time":0,"x":0},{"time":0.5,"x":50},{"time":1,"x":100}]},
                {"trackType":"visibility","keyframes":[{"time":0,"alpha":1},{"time":1,"alpha":0}]}
            ]}}
        },{"id":"hand","parentId":"root","name":"right"},{"id":"outside","name":"hand"}]}}]}]});
    d
}

#[test]
fn duplicate_is_independent_and_not_started_automatically() {
    let d = document();
    let mut draft = Draft::new(&d, 0);
    let o = &mut draft.data.owner;
    let a = duplicate(o, "move").unwrap();
    let b = duplicate(o, "move").unwrap();
    assert_ne!(a, b);
    assert_ne!(o["animations"][&a]["name"], o["animations"][&b]["name"]);
    assert_eq!(o["animations"][&a]["id"], a);
    assert_eq!(
        o["animations"][&a]["tracks"],
        o["animations"]["move"]["tracks"]
    );
    o["animations"][&a]["name"] = json!("Custom");
    o["animations"][&a]["tracks"][0]["keyframes"][0]["x"] = json!(75);
    assert_eq!(o["animations"]["move"]["name"], "Move");
    assert_eq!(o["animations"]["move"]["tracks"][0]["keyframes"][0]["x"], 0);
    assert_eq!(arr(o, "initialAnimations").len(), 1);
}

#[test]
fn batch_delete_across_tracks_is_one_undo_and_redo() {
    let mut d = document();
    let snapshot = d.p.clone();
    let mut draft = Draft::new(&d, 0);
    let before = draft.data.clone();
    let mut ruler = Ruler::default();
    ruler.select(0, 0, false);
    ruler.select(0, 2, true);
    ruler.select(1, 1, true);
    ruler.select(1, 0, true);
    ruler.select(1, 0, true); // toggle off
    assert_eq!(ruler.delete(&mut draft.data.owner["animations"]["move"]), 3);
    draft.record(before, None);
    let changed = draft.data.owner.clone();
    assert_eq!(
        changed["animations"]["move"]["tracks"][0]["keyframes"],
        json!([{"time":0.5,"x":50}])
    );
    assert_eq!(
        changed["animations"]["move"]["tracks"][1]["keyframes"],
        json!([{"time":0,"alpha":1}])
    );
    assert!(draft.history(false));
    assert!(!draft.dirty());
    assert!(!draft.history(false));
    assert!(draft.history(true));
    assert_eq!(draft.data.owner, changed);
    assert_eq!(d.p, snapshot);
    draft.apply(&mut d).unwrap();
    assert_eq!(d.objs()[0]["animations"], changed["animations"]);
}

#[test]
fn draft_conflict_is_atomic_and_discard_does_not_change_project() {
    let mut d = document();
    let original = d.p.clone();
    let mut discarded = Draft::new(&d, 0);
    discarded.data.owner["alias"] = json!("draft");
    discarded.data.presets = json!([{"name":"draft preset"}]);
    drop(discarded);
    assert_eq!(d.p, original);

    let mut draft = Draft::new(&d, 0);
    draft.data.owner["alias"] = json!("draft");
    draft.data.owner["animations"]["move"]["name"] = json!("draft");
    d.scene_mut()["setup"]["objects"][0]["animations"]["move"]["name"] = json!("external");
    let before = d.p.clone();
    assert!(draft.apply(&mut d).is_err());
    assert_eq!(d.p, before);
    d.scene_mut()["id"] = json!("another-scene");
    assert!(draft.index(&d).is_none());
}

#[test]
fn draft_applies_only_edited_fields_and_groups_drag_samples() {
    let mut d = document();
    let mut draft = Draft::new(&d, 0);
    for x in [2, 4, 12] {
        let before = draft.data.clone();
        draft.data.owner["animations"]["move"]["tracks"][0]["keyframes"][0]["x"] = json!(x);
        draft.record(before, Some(1));
    }
    assert!(draft.history(false));
    assert!(!draft.undoable());
    assert!(!draft.dirty());
    assert!(draft.history(true));
    d.scene_mut()["setup"]["objects"][0]["x"] = json!(11);
    d.scene_mut()["setup"]["objects"][0]["alias"] = json!("outside workbench");
    d.object = "hand".into();
    draft.apply(&mut d).unwrap();
    assert_eq!(d.objs()[0]["x"], 11);
    assert_eq!(d.objs()[0]["alias"], "outside workbench");
    assert_eq!(
        d.objs()[0]["animations"]["move"]["tracks"][0]["keyframes"][0]["x"],
        12
    );
}

#[test]
fn mapping_is_per_target_and_overwrite_needs_confirmation() {
    let d = document();
    let preset = json!({"name":"Move","loop":true,"expectedTargets":[
        {"key":"self","recommendedName":"_self"},{"key":"arm","recommendedName":"missing"},
        {"key":"extra","recommendedName":"extra","optional":true}],"targetTracks":[
        {"targetKey":"self","tracks":[{"trackType":"visibility"}]},
        {"targetKey":"arm","tracks":[{"trackType":"transform"}]},
        {"targetKey":"extra","tracks":[{"trackType":"effect"}]}]});
    assert!(bind(d.objs(), "root", &preset).is_err());
    let mut map = HashMap::from([("arm".into(), "outside".into())]);
    assert!(bind_mapped(d.objs(), "root", &preset, &map).is_err());
    map.insert("arm".into(), SKIP.into());
    assert!(bind_mapped(d.objs(), "root", &preset, &map).is_err());
    map.insert("arm".into(), "hand".into());
    map.insert("extra".into(), SKIP.into());
    let a = bind_mapped(d.objs(), "root", &preset, &map).unwrap();
    assert_eq!(arr(&a, "tracks").len(), 2);
    assert_eq!(a["tracks"][0]["targetObjectId"], "_self");
    assert_eq!(a["tracks"][1]["targetObjectId"], "hand");
    let mut owner = d.objs()[0].clone();
    assert!(install(&mut owner, a.clone(), false).is_err());
    assert_eq!(owner, d.objs()[0]);
    assert_eq!(install(&mut owner, a, true).unwrap(), "move");
    assert_eq!(owner["animations"]["move"]["id"], "move");
    assert_eq!(
        owner["initialAnimations"],
        json!([{"name":"Move","loop":true}])
    );

    let mut library = json!([{"id":"keep","name":"Move"}]);
    assert!(save(&mut library, preset.clone(), false).is_err());
    assert_eq!(library, json!([{"id":"keep","name":"Move"}]));
    save(&mut library, preset, true).unwrap();
    assert_eq!(library[0]["id"], "keep");
    assert!(library[0]["targetTracks"].is_array());
}

#[test]
fn shared_clock_steps_and_subset_follows_track_reordering() {
    let mut ruler = Ruler::default();
    ruler.select(0, 0, false);
    ruler.select(2, 1, true);
    ruler.excluded.insert(2);
    ruler.remap_tracks(|t| Some([1, 2, 0][t]));
    assert_eq!(ruler.track, 0);
    assert_eq!(ruler.primary, Some((0, 1)));
    assert_eq!(
        ruler.keys.into_iter().collect::<Vec<_>>(),
        vec![(0, 1), (1, 0)]
    );
    assert_eq!(ruler.excluded.into_iter().collect::<Vec<_>>(), vec![0]);
    let mut ruler = Ruler::default();
    ruler.step(40., 90.);
    assert_eq!(ruler.time, 40.);
    ruler.step(80., 90.);
    assert_eq!(ruler.time, 90.);
    ruler.step(-100., 90.);
    assert_eq!(ruler.time, 0.);
}

#[test]
fn motion_json_roundtrip_rebinds_named_parts_and_preserves_curve() -> anyhow::Result<()> {
    let d = document();
    let mut anim = d.objs()[0]["animations"]["move"].clone();
    anim["tracks"][0]["targetObjectId"] = json!("hand");
    anim["tracks"][0]["keyframes"][0]["aaCurve"] = json!([[0, 0], [0.4, 0], [0.6, 1], [1, 1]]);
    let p = preset(d.objs(), "root", &anim)?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("move.json");
    library::write(&path, &p)?;
    let loaded = library::read(&path)?;
    assert_ne!(loaded["id"], p["id"]);
    let mut objects = d.objs().to_vec();
    objects[1]["id"] = json!("new-hand");
    let bound = bind(&objects, "root", &loaded)?;
    let track = arr(&bound, "tracks")
        .iter()
        .find(|v| v["targetObjectId"] == "new-hand")
        .unwrap();
    assert_eq!(track["keyframes"], anim["tracks"][0]["keyframes"]);
    assert!(library::write(&path, &json!({})).is_err());
    assert!(library::read(&path).is_ok());
    let mut invalid = p;
    invalid["targetTracks"][0]["targetKey"] = json!("missing");
    std::fs::write(&path, serde_json::to_vec(&invalid)?)?;
    assert!(library::read(&path).is_err());
    Ok(())
}
