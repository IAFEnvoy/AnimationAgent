mod merge;
mod plugin;
mod project;
mod render;
mod screenplay_import;
#[cfg(feature = "smoke-sp04")]
mod sp04_fixtures;
mod storage;
mod timeline;
mod transforms;
use crate::{agent, editor::*, mcp};
use serde_json::{Value as V, json};
use std::{fs, path::PathBuf};
struct TestFile(PathBuf);
impl TestFile {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "aa-{}-{}.anime",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        create(&p).unwrap();
        Self(p)
    }
}
impl Drop for TestFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        let _ = fs::remove_file(self.0.with_extension("anime.lock"));
    }
}
fn rename(s: &V, title: &str) -> (V, V) {
    (
        s.clone(),
        apply(s, vec![Command::Title { text: title.into() }]).unwrap(),
    )
}
