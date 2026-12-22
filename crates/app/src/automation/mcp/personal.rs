use super::*;
use crate::project::personal::Store;
pub(super) fn specs() -> [V; 3] {
    let string = json!({"type":"string","minLength":1});
    let version = json!({"type":"integer","minimum":1});
    [
        tool(
            "search_library",
            "Search local personal assets. Up to 50 results per page; no paths.",
            json!({"query":{"type":"string"},"offset":{"type":"integer","minimum":0}}),
            &[],
        ),
        tool(
            "inspect_library_item",
            "Preview dependencies for an exact library version and obtain project revision.",
            json!({"id":string,"version":version}),
            &["id", "version"],
        ),
        tool(
            "import_library_item",
            "Explicitly copy an asset and dependencies into the project. Does not place it or update existing instances.",
            json!({"id":string,"version":version,"revision":string}),
            &["id", "version", "revision"],
        ),
    ]
}
fn lookup(store: &Store, args: &V) -> Result<V> {
    store.get(
        args["id"].as_str().context("需要素材 ID")?,
        args["version"].as_i64().context("需要素材版本")?,
    )
}
pub(super) fn read(p: &V, name: &str, args: &V) -> Result<V> {
    let store = Store::current()?;
    let rev = tracks::project_revision(p);
    if name == "search_library" {
        let items = store.list(
            args["query"].as_str().unwrap_or_default(),
            "",
            args["offset"].as_u64().unwrap_or_default().min(10000000) as usize,
        )?;
        return Ok(json!({"revision":rev,"items":items}));
    }
    let m = lookup(&store, args)?;
    let deps = crate::timeline::arr(&m["data"], "entries")
        .iter()
        .take(100)
        .map(|e| json!({"kind":e["kind"],"title":e["item"]["name"]}))
        .collect::<Vec<_>>();
    Ok(
        json!({"revision":rev,"kind":m["kind"],"title":m["title"],"dependencies":deps,"count":crate::timeline::arr(&m["data"],"entries").len(),"files":m["files"].as_object().map(|x|x.len())}),
    )
}
pub(super) fn import(p: &mut V, base: &Path, args: &V) -> Result<V> {
    tracks::check_project_revision(p, args["revision"].as_str().context("需要工程版本")?)?;
    let store = Store::current()?;
    let m = lookup(&store, args)?;
    ensure!(m["kind"] != "project", "工程模板请从欢迎页新建");
    let item = store.import(m, base, p)?;
    Ok(json!({"revision":tracks::project_revision(p),"asset_id":item["id"]}))
}
