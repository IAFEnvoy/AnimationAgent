//! Only remove catalog references here. Physical deletion always requires a
//! separate health scan, including covers and every remaining revision.
use super::*;
use sha2::{Digest, Sha256};

#[derive(PartialEq, Eq)]
pub struct Preview {
    pub summary: String,
    root: PathBuf,
    id: String,
    trash: bool,
    fingerprint: [u8; 32],
    count: usize,
}

impl Store {
    pub fn oldest(&self, id: &str) -> Result<i64> {
        Ok(self
            .db
            .query_row("SELECT min(v) FROM revision WHERE item=?", [id], |r| {
                r.get(0)
            })?)
    }

    pub fn preview_reclaim(&self, id: &str, trash: bool) -> Result<Preview> {
        let _guard = self.exclusive()?;
        preview(&self.db, &self.root, id, trash)
    }

    pub fn reclaim(&mut self, previous: Preview) -> Result<()> {
        let _guard = self.exclusive()?;
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let id = &previous.id;
        let current = preview(&tx, &self.root, id, previous.trash)?;
        ensure!(current == previous, "库或版本已变化，请重新预览");
        transfer::commit_phase()?;
        let removed = tx.execute(
            "DELETE FROM revision WHERE item=?1 AND (?2 OR v < (SELECT v FROM item WHERE id=?1))",
            params![id, previous.trash],
        )?;
        ensure!(removed == previous.count, "版本数量发生变化，已撤回");
        if previous.trash {
            tx.execute("DELETE FROM cover WHERE id=?", [id])?;
            ensure!(
                tx.execute("DELETE FROM item WHERE id=? AND trash=1", [id])? == 1,
                "条目已恢复"
            );
        }
        tx.commit()?;
        Ok(())
    }
}

fn preview(db: &Connection, root: &Path, id: &str, trash: bool) -> Result<Preview> {
    regular(root)?;
    let (title, latest): (String, i64) = db
        .query_row(
            "SELECT title,v FROM item WHERE id=? AND trash=?",
            params![id, trash],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .context("条目不存在或状态已改变")?;
    let mut digest = Sha256::new();
    let mut files = BTreeMap::<String, (u64, bool, bool)>::new();
    let mut count = 0;
    let mut head = false;
    let mut stmt = db.prepare("SELECT item,v,manifest FROM revision ORDER BY item,v")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        transfer::check()?;
        let owner: String = row.get(0)?;
        let v: i64 = row.get(1)?;
        let raw: String = row.get(2)?;
        digest.update(serde_json::to_vec(&(&owner, v, &raw))?);
        let m: V = serde_json::from_str(&raw)?;
        ensure!(
            m["schema"] == 1 && m["data"]["entries"].is_array(),
            "素材清单损坏，停止回收"
        );
        if owner == id {
            ensure!(v > 0 && v <= latest, "版本序列损坏");
            head |= v == latest;
        }
        let remove = owner == id && (trash || v < latest);
        if remove {
            count += 1;
        }
        for fp in m["files"].as_object().context("文件清单损坏")?.values() {
            let hash = st(fp, "sha256");
            ensure!(health::hex(hash, 64), "文件摘要异常");
            let bytes = fp["size"].as_u64().context("文件大小缺失")?;
            let entry = files.entry(hash.into()).or_insert((bytes, false, false));
            ensure!(entry.0 == bytes, "文件大小记录不一致");
            entry.1 |= remove;
            entry.2 |= !remove;
        }
    }
    ensure!(head && count > 0, "缺少当前版本或没有可回收的历史版本");
    let mut stmt = db.prepare("SELECT id,hash FROM cover ORDER BY id")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        transfer::check()?;
        let owner: String = row.get(0)?;
        let hash: String = row.get(1)?;
        ensure!(health::hex(&hash, 64), "封面摘要异常");
        digest.update(serde_json::to_vec(&(&owner, &hash))?);
        if !(trash && owner == id)
            && let Some(entry) = files.get_mut(&hash)
        {
            entry.2 = true;
        }
    }
    let bytes: u128 = files
        .values()
        .filter(|f| f.1 && !f.2)
        .map(|f| u128::from(f.0))
        .sum();
    let scope = if trash {
        "永久删除此回收站条目及全部版本".to_owned()
    } else {
        format!("删除历史版本，仅保留 v{latest}")
    };
    Ok(Preview {
        summary: format!(
            "{title} · {id}\n{scope}（共删除 {count} 个版本）。预计解除独占引用 {bytes} 字节。已导入工程副本不变。"
        ),
        root: root.canonicalize()?,
        id: id.into(),
        trash,
        count,
        fingerprint: digest.finalize().into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    #[test]
    fn stale_cancelled_and_interrupted_reclamation_preserve_head_and_shared_bytes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Store::open(&dir.path().join("lib"))?;
        let p = json!({"assets":{"props":[{"id":"p","name":"树","url":"tree.png"}]}});
        let make = |db: &Store| db.prepare(capture(&p, "props", "p")?, dir.path());
        image::RgbaImage::new(2, 2).save(dir.path().join("tree.png"))?;
        let id = db.publish(make(&db)?, None)?;
        db.publish(make(&db)?, Some((&id, 1)))?;
        let stale = db.preview_reclaim(&id, false)?;
        assert!(stale.summary.contains("独占引用 0 字节"));
        db.publish(make(&db)?, Some((&id, 2)))?;
        assert!(db.reclaim(stale).is_err());
        let cancelled = db.preview_reclaim(&id, false)?;
        let token = Arc::new(Progress::default());
        token.cancel();
        assert!(token.run(|| db.reclaim(cancelled)).is_err());
        let preview = db.preview_reclaim(&id, false)?;
        db.reclaim(preview)?;
        assert_eq!(db.oldest(&id)?, 3);
        assert!(db.get(&id, 1).is_err());
        assert!(db.get(&id, 3).is_ok());
        db.flag(&id, "trash")?;
        let preview = db.preview_reclaim(&id, true)?;
        db.db.execute_batch("CREATE TEMP TRIGGER fail_delete BEFORE DELETE ON item BEGIN SELECT RAISE(ABORT,'disk full'); END;")?;
        assert!(db.reclaim(preview).is_err());
        assert_eq!(db.oldest(&id)?, 3);
        db.db.execute_batch("DROP TRIGGER fail_delete")?;
        let preview = db.preview_reclaim(&id, true)?;
        db.reclaim(preview)?;
        assert_eq!(db.count("", "trash")?, 0);
        assert_eq!(health::scan(&db)?.orphan_count, 1);
        Ok(())
    }
}
