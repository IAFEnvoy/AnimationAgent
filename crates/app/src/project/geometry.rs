//! Scene-local vector resources. The editable in-memory model stays unchanged.
//! XML stores one compact numeric payload per distinct definition instead of
//! producing a subtree for every coordinate of every instance.
use super::*;
use std::collections::HashMap;

pub(super) fn name(scene: &V) -> Result<String> {
    Ok(format!(
        "geometry/{:x}.xml",
        Sha256::digest(crate::editor::id(scene)?.as_bytes())
    ))
}
fn vectors(scene: &mut V) -> impl Iterator<Item = &mut V> {
    scene
        .get_mut("setup")
        .and_then(|v| v.get_mut("objects"))
        .and_then(V::as_array_mut)
        .into_iter()
        .flatten()
        .filter_map(|o| o.get_mut("aaVector"))
}
// Charge repeated references for their expanded size on both write and read.
pub(super) fn split(scene: &mut V, budget: &mut u64) -> Result<Option<String>> {
    let mut defs = Vec::new();
    let mut ids = HashMap::new();
    for vector in vectors(scene) {
        if !vector.is_object() {
            continue;
        }
        let payload = serde_json::to_string(vector)?;
        *budget = budget
            .checked_sub(payload.len() as u64)
            .context("矢量资源展开超限")?;
        let hash = Sha256::digest(payload.as_bytes());
        let id = *ids.entry(hash).or_insert_with(|| {
            let id = defs.len();
            defs.push(V::String(payload));
            id
        });
        *vector = json!({"definition":id});
    }
    Ok((!defs.is_empty()).then(|| xml::encode(&V::Array(defs))))
}
pub(super) fn restore(scene: &mut V, table: V, budget: &mut u64) -> Result<()> {
    let defs = table.as_array().context("矢量资源表无效")?;
    let mut seen = HashSet::new();
    for vector in vectors(scene) {
        if !vector.is_object() {
            continue;
        }
        let id = vector["definition"].as_u64().context("缺少矢量索引")?;
        let payload = defs
            .get(usize::try_from(id)?)
            .and_then(V::as_str)
            .context("矢量索引越界")?;
        *budget = budget
            .checked_sub(payload.len() as u64)
            .context("矢量资源展开超限")?;
        *vector = serde_json::from_str(payload).context("矢量数据损坏")?;
        ensure!(vector.is_object(), "矢量定义无效");
        seen.insert(id);
    }
    ensure!(
        !defs.is_empty() && seen.len() == defs.len(),
        "矢量资源表不匹配"
    );
    Ok(())
}
#[test]
fn geometry_is_shared_on_disk_and_independent_when_edited() -> Result<()> {
    let v = json!({"frames":[{"styles":[{"name":"<&>中文","number":1.25}]}]});
    let mut scene = json!({"setup":{"objects":[{"aaVector":v},{"aaVector":v},{"name":"other"}]}});
    let original = scene.clone();
    let xml = split(&mut scene, &mut { MAX_XML })?.unwrap();
    let table = xml::decode(&xml)?;
    assert_eq!(table.as_array().unwrap().len(), 1);
    assert!(restore(&mut scene.clone(), table.clone(), &mut 1).is_err());
    let mut bad = scene.clone();
    bad["setup"]["objects"][0]["aaVector"]["definition"] = json!(999);
    assert!(restore(&mut bad, table.clone(), &mut { MAX_XML }).is_err());
    restore(&mut scene, table, &mut { MAX_XML })?;
    assert_eq!(original, scene);
    scene["setup"]["objects"][0]["aaVector"]["frames"] = json!([]);
    assert_eq!(scene["setup"]["objects"][1]["aaVector"], v);
    Ok(())
}
