//! Personal catalog. Only manifests and immutable content live in the library.
use super::{document::push, editor::uid, package};
use crate::timeline::{arr, st};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, params};
use serde_json::{Value as V, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
};
mod layers;
mod snapshot;
mod transfer;
pub use transfer::Progress;
pub mod health;
pub mod reclaim;
pub mod update;
pub use snapshot::capture;
#[cfg(test)]
mod tests;
fn settings() -> Result<PathBuf> {
    Ok(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").context("找不到用户目录")?)
            .join("AnimationAgent/library-location.json"),
    )
}
pub fn location() -> Result<PathBuf> {
    let p = settings()?;
    match fs::read(&p) {
        Ok(b) => {
            let path: PathBuf = serde_json::from_slice(&b)?;
            ensure!(
                path.is_absolute() && path.join("catalog.sqlite").is_file(),
                "自定义素材库不可用，请检查磁盘或切换目录"
            );
            Ok(path)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(p.with_file_name("library-v1")),
        Err(e) => Err(e.into()),
    }
}
pub fn switch(dir: Option<&Path>) -> Result<()> {
    let _lock = transfer::config_lock()?;
    switch_locked(dir)
}
fn switch_locked(dir: Option<&Path>) -> Result<()> {
    let config = settings()?;
    let Some(dir) = dir else {
        if config.try_exists()? {
            fs::remove_file(config)?
        }
        return Ok(());
    };
    ensure!(dir.is_absolute() && dir.is_dir(), "请选择本机目录");
    let root = dir.join("library-v1");
    Store::open(&root)?;
    let parent = config.parent().unwrap();
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer(&mut tmp, &root)?;
    tmp.as_file().sync_all()?;
    tmp.persist(config)?;
    Ok(())
}
fn regular(path: &Path) -> Result<()> {
    let m = fs::symlink_metadata(path)?;
    ensure!(!m.is_symlink(), "不支持链接目录或文件");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(m.file_attributes() & 0x400 == 0, "不支持重解析点");
    }
    Ok(())
}
fn sub(parent: &Path, name: &str) -> Result<PathBuf> {
    let p = parent.join(name);
    if let Err(e) = fs::create_dir(&p)
        && e.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(e.into());
    }
    regular(&p)?;
    ensure!(p.is_dir(), "目标不是目录");
    Ok(p)
}
pub struct Store {
    configured: bool,
    root: PathBuf,
    db: Connection,
}
impl Store {
    pub fn current() -> Result<Self> {
        let mut db = Self::open(&location()?)?;
        db.configured = true;
        Ok(db)
    }
    pub fn open(root: &Path) -> Result<Self> {
        fs::create_dir_all(root)?;
        regular(root)?;
        let path = root.join("catalog.sqlite");
        if path.try_exists()? {
            regular(&path)?
        }
        let db = Connection::open(path)?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS item(id TEXT PRIMARY KEY,kind TEXT NOT NULL,title TEXT NOT NULL,tags TEXT NOT NULL,v INTEGER NOT NULL,fav INTEGER DEFAULT 0,used INTEGER DEFAULT 0,trash INTEGER DEFAULT 0);
 CREATE TABLE IF NOT EXISTS cover(id TEXT PRIMARY KEY,hash TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS revision(item TEXT,v INTEGER,manifest TEXT NOT NULL,PRIMARY KEY(item,v));CREATE INDEX IF NOT EXISTS recent ON item(trash,used DESC);CREATE INDEX IF NOT EXISTS browse_items ON item(trash);")?;
        Ok(Self {
            configured: false,
            root: root.into(),
            db,
        })
    }
    pub fn list(&self, q: &str, filter: &str, offset: usize) -> Result<Vec<V>> {
        self.window(q, filter, offset, 50)
    }
    const FILTER: &'static str =
        " FROM item WHERE trash=(?2='trash') AND (?2!='favorites' OR fav=1)
        AND (?2!='recent' OR used>0) AND (?2!='project' OR kind='project')
        AND (?1='' OR instr(lower(title||' '||tags||' '||kind),lower(?1))>0)";
    pub fn count(&self, q: &str, filter: &str) -> Result<usize> {
        let count: i64 = self.db.query_row(
            &format!("SELECT count(*){}", Self::FILTER),
            [q, filter],
            |r| r.get(0),
        )?;
        Ok(usize::try_from(count)?)
    }
    pub fn window(&self, q: &str, filter: &str, offset: usize, limit: usize) -> Result<Vec<V>> {
        ensure!(limit <= 256, "素材列表窗口过大");
        let order = if filter == "recent" {
            "used DESC,rowid DESC"
        } else {
            "rowid DESC"
        };
        let mut stmt = self.db.prepare(&format!(
            "SELECT id,kind,title,tags,v,fav{} ORDER BY {order} LIMIT ?3 OFFSET ?4",
            Self::FILTER
        ))?;
        let limit = i64::try_from(limit)?;
        let offset = i64::try_from(offset)?;
        let rows = stmt.query_map(params![q, filter, limit, offset], |r| {
            Ok(json!({
                "id":r.get::<_,String>(0)?,"kind":r.get::<_,String>(1)?,
                "title":r.get::<_,String>(2)?,"tags":r.get::<_,String>(3)?,
                "version":r.get::<_,i64>(4)?,"favorite":r.get::<_,bool>(5)?
            }))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    pub fn covers(&self, rows: &[V]) -> Result<BTreeMap<String, PathBuf>> {
        let mut stmt = self.db.prepare("SELECT hash FROM cover WHERE id=?")?;
        let mut paths = BTreeMap::new();
        for row in rows {
            let id = st(row, "id");
            if let Ok(hash) = stmt.query_row([id], |r| r.get::<_, String>(0)) {
                if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                    continue;
                }
                let blobs = self.root.join("blobs");
                let dir = blobs.join(&hash[..2]);
                let path = dir.join(hash);
                if regular(&blobs).is_ok()
                    && regular(&dir).is_ok()
                    && regular(&path).is_ok()
                    && path.is_file()
                {
                    paths.insert(id.to_owned(), path);
                }
            }
        }
        Ok(paths)
    }
    pub fn flag(&self, id: &str, action: &str) -> Result<()> {
        let _writer = self.exclusive()?;
        let sql = match action {
            "favorite" => "UPDATE item SET fav=1-fav WHERE id=?",
            "trash" => "UPDATE item SET trash=1-trash WHERE id=?",
            _ => "UPDATE item SET used=(SELECT max(used)+1 FROM item) WHERE id=?",
        };
        ensure!(self.db.execute(sql, [id])? == 1, "条目不存在");
        Ok(())
    }
    fn blob(&self, h: &str) -> Result<PathBuf> {
        ensure!(
            h.len() == 64 && h.bytes().all(|c| c.is_ascii_hexdigit()),
            "无效摘要"
        );
        Ok(sub(&sub(&self.root, "blobs")?, &h[..2])?.join(h))
    }
    pub fn prepare(&self, mut manifest: V, base: &Path) -> Result<Plan> {
        let mut files = BTreeMap::new();
        let mut urls = BTreeMap::new();
        let mut added = 0;
        let mut index = json!({});
        package::visit(&mut manifest["data"], &mut |url| {
            if let Some(old) = urls.get(url) {
                return Ok(String::clone(old));
            }
            let path = crate::render::resolve(base, url)?;
            let ext = path
                .extension()
                .and_then(|x| x.to_str())
                .context("素材缺少扩展名")?
                .to_ascii_lowercase();
            ensure!(media(&ext), "不支持收录此文件类型：{ext}");
            let info = transfer::fingerprint(&path)?;
            let h = st(&info, "sha256");
            let mut key = format!("{h}.{ext}");
            let mut sources = vec![(key.clone(), path.clone(), info.clone())];
            if let Some(side) = package::side(url)
                && base.join(&side).is_file()
            {
                let timing = crate::render::resolve(base, &side)?;
                let fp = transfer::fingerprint(&timing)?;
                key = format!("{}-{}.{ext}", &h[..32], &st(&fp, "sha256")[..32]);
                sources[0].0 = key.clone();
                sources.push((package::side(&key).unwrap(), timing, fp));
            }
            for (key, path, fp) in sources {
                let hash = st(&fp, "sha256");
                if !files.contains_key(hash) && !self.blob(hash)?.try_exists()? {
                    added += fp["size"].as_u64().unwrap()
                }
                files.insert(hash.to_owned(), path);
                index[key] = fp;
            }
            urls.insert(url.to_owned(), key.clone());
            Ok(key)
        })?;
        manifest["files"] = index;
        Ok(Plan {
            manifest,
            files,
            added,
            root: self.root.clone(),
        })
    }
    pub fn publish(&mut self, plan: Plan, prior: Option<(&str, i64)>) -> Result<String> {
        let _writer = self.exclusive()?;
        ensure!(plan.root == self.root, "素材库已切换");
        for (h, src) in &plan.files {
            copy_verified(src, &self.blob(h)?, h)?;
        }
        transfer::commit_phase()?;
        let m = plan.manifest;
        let kind = st(&m, "kind");
        let title = st(&m, "title");
        let tags = st(&m, "tags");
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let (id, v) = if let Some((id, v)) = prior {
            ensure!(tx.execute("UPDATE item SET title=?,tags=?,v=v+1 WHERE id=? AND v=? AND kind=? AND trash=0",params![title,tags,id,v,kind])?==1,"条目版本或类别不匹配");
            (id.to_owned(), v + 1)
        } else {
            let id = uid();
            tx.execute(
                "INSERT INTO item(id,kind,title,tags,v) VALUES(?,?,?,?,1)",
                params![id, kind, title, tags],
            )?;
            (id, 1)
        };
        tx.execute(
            "INSERT INTO revision VALUES(?,?,?)",
            params![id, v, m.to_string()],
        )?;
        tx.execute("DELETE FROM cover WHERE id=?", [&id])?;
        let primary = arr(&m["data"], "entries")
            .iter()
            .find(|e| e["item"]["id"] == m["key"])
            .map(|e| &e["item"])
            .unwrap_or(&V::Null);
        let candidates = [
            st(primary, "stillFrameCustomUrl"),
            st(primary, "thumbnailPath"),
            st(primary, "url"),
            st(&primary["defaultFrame"], "url"),
        ];
        if let Some(name) = candidates
            .into_iter()
            .chain(
                m["files"]
                    .as_object()
                    .into_iter()
                    .flat_map(|o| o.keys().map(String::as_str)),
            )
            .find(|s| {
                matches!(
                    s.rsplit('.').next(),
                    Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp")
                ) && m["files"][*s].is_object()
            })
        {
            tx.execute(
                "INSERT INTO cover VALUES(?,?)",
                params![id, st(&m["files"][name], "sha256")],
            )?;
        }
        tx.commit()?;
        Ok(id)
    }
    pub fn get(&self, id: &str, v: i64) -> Result<V> {
        let s:String=self.db.query_row("SELECT manifest FROM revision JOIN item ON item.id=revision.item WHERE item.id=? AND revision.v=? AND trash=0",params![id,v],|r|r.get(0)).context("找不到素材版本")?;
        let mut m: V = serde_json::from_str(&s)?;
        ensure!(m.is_object(), "无效素材清单");
        m.as_object_mut().unwrap().remove("replaceGroup");
        m["source"] = json!({"id":id,"version":v});
        ensure!(
            m["schema"] == 1 && m["files"].is_object() && m["data"]["entries"].is_array(),
            "无效素材版本"
        );
        Ok(m)
    }
    pub fn import(&self, mut m: V, base: &Path, p: &mut V) -> Result<V> {
        // Do not race a history purge followed by orphan removal. Recheck the
        // exact immutable revision after obtaining the library lock.
        let _guard = self.exclusive()?;
        if let Some(id) = m["source"]["id"].as_str() {
            let version = m["source"]["version"].as_i64().context("缺少来源版本")?;
            let mut current = self.get(id, version)?;
            if let Some(group) = m.get("replaceGroup") {
                current["replaceGroup"] = group.clone();
            }
            ensure!(current == m, "素材清单已变化，请重新预览");
        }
        let root = base.canonicalize()?;
        ensure!(
            !root.starts_with(self.root.canonicalize()?),
            "不能在素材库内创建工程"
        );
        ensure!(
            (m["kind"] == "project") == p.is_null(),
            "工程模板仅用于新建"
        );
        let mut inputs = vec![];
        for (name, fp) in m["files"].as_object().context("文件清单损坏")? {
            let h = st(fp, "sha256");
            let src = self.blob(h)?;
            ensure!(
                name.len() < 90
                    && name.bytes().all(|b| b.is_ascii_hexdigit()
                        || b == b'-'
                        || b == b'.'
                        || b.is_ascii_lowercase())
                    && (name.ends_with(".timing.json")
                        || media(name.rsplit('.').next().unwrap_or(""))),
                "非法素材名称"
            );
            package::safe(name)?;
            regular(&src)?;
            ensure!(transfer::fingerprint(&src)? == *fp, "素材文件损坏");
            inputs.push((name.clone(), src, h.to_owned()));
        }
        let files = m["files"].clone();
        package::visit(&mut m["data"], &mut |url| {
            ensure!(files.get(url).is_some(), "文件清单不完整");
            Ok(format!("assets/library/{url}"))
        })?;
        if !inputs.is_empty() {
            let dest = sub(&sub(&root, "assets")?, "library")?;
            for (name, src, h) in inputs {
                copy_verified(&src, &dest.join(name), &h)?;
            }
        }
        transfer::commit_phase()?;
        snapshot::merge(m, p)
    }
}
fn media(ext: &str) -> bool {
    matches!(
        ext,
        "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "gif"
            | "bmp"
            | "wav"
            | "mp3"
            | "flac"
            | "ogg"
            | "m4a"
            | "aac"
            | "mp4"
            | "mov"
            | "mkv"
            | "webm"
            | "avi"
            | "m4v"
            | "svg"
    )
}
fn copy_verified(src: &Path, dest: &Path, h: &str) -> Result<()> {
    if !dest.try_exists()? {
        let mut tmp = tempfile::NamedTempFile::new_in(dest.parent().unwrap())?;
        let copied = transfer::stream(src, &mut tmp)?;
        ensure!(copied["sha256"] == h, "源文件已改变");
        tmp.as_file().sync_all()?;
        tmp.flush()?;
        ensure!(
            transfer::fingerprint(tmp.path())?["sha256"] == h,
            "复制期间源文件发生变化"
        );
        match tmp.persist_noclobber(dest) {
            Ok(_) => return Ok(()),
            Err(e) if e.error.kind() != std::io::ErrorKind::AlreadyExists => return Err(e.into()),
            _ => {}
        }
    }
    regular(dest)?;
    ensure!(
        transfer::fingerprint(dest)?["sha256"] == h,
        "同名文件损坏，未覆盖"
    );
    Ok(())
}
pub struct Plan {
    pub manifest: V,
    files: BTreeMap<String, PathBuf>,
    pub added: u64,
    root: PathBuf,
}

pub fn changes(old: &V, new: &V) -> String {
    fn keys(m: &V) -> BTreeSet<&str> {
        m["files"]
            .as_object()
            .into_iter()
            .flat_map(|o| o.keys().map(String::as_str))
            .collect()
    }
    let (a, b) = (keys(old), keys(new));
    let mut fields = BTreeSet::new();
    for k in ["title", "tags"] {
        if old[k] != new[k] {
            fields.insert(if k == "title" { "名称" } else { "标签" });
        }
    }
    let base = |v: &V| v["data"]["base"]["meta"].clone();
    if base(old) != base(new) {
        fields.insert("画幅或全局设置");
    }
    if old["data"]["entries"] != new["data"]["entries"] {
        fields.insert("素材或依赖");
    }
    let setups = |v: &V| {
        arr(&v["data"]["base"], "episodes")
            .iter()
            .map(|ep| {
                arr(ep, "scenes")
                    .iter()
                    .map(|s| json!([s["setup"], s["aaSubtitles"]]))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    if setups(old) != setups(new) {
        fields.insert("分场、布景或字幕");
    }
    let entries = |m: &V| {
        arr(&m["data"], "entries")
            .iter()
            .map(|e| {
                (
                    (st(e, "kind").to_owned(), st(&e["item"], "id").to_owned()),
                    crate::project::document::project_hash(&e["item"]),
                )
            })
            .collect::<BTreeMap<_, _>>()
    };
    let (before, after) = (entries(old), entries(new));
    let added = after.keys().filter(|k| !before.contains_key(*k)).count();
    let removed = before.keys().filter(|k| !after.contains_key(*k)).count();
    let changed = after
        .iter()
        .filter(|(k, v)| before.get(*k).is_some_and(|prior| prior != *v))
        .count();
    format!(
        "文件 +{} / −{} · 定义新增 {added}、修改 {changed}、移除 {removed} · {}",
        b.difference(&a).count(),
        a.difference(&b).count(),
        if fields.is_empty() {
            "无属性变化".into()
        } else {
            fields.into_iter().collect::<Vec<_>>().join("、")
        }
    )
}
