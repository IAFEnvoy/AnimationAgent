use super::*;
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};
use std::fs;

#[derive(Default)]
pub(super) struct Store {
    pub(super) project: PathBuf,
    path: Option<PathBuf>,
    enabled: bool,
    revision: Option<String>,
    memory: String,
    draft_memory: String,
    error: String,
}
#[derive(Deserialize)]
struct Archive {
    version: u32,
    scope: String,
    active: usize,
    sessions: Vec<Session>,
}
const LIMIT: usize = 32 * 1024 * 1024;
fn scope(cfg: &Config) -> String {
    format!(
        "{:x}",
        Sha256::digest(json!([cfg.base, cfg.model, cfg.thinking]).to_string())
    )
}
fn location(root: &Path, project: &Path) -> Result<PathBuf> {
    let key = Sha256::digest(project.canonicalize()?.as_os_str().as_encoded_bytes());
    Ok(root
        .join("AnimationAgent/Chat")
        .join(format!("{key:x}.sqlite3")))
}
fn memory_read(file: &Path) -> Result<String> {
    if !file.try_exists()? {
        return Ok(String::new());
    }
    let db = Connection::open_with_flags(file, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    Ok(
        db.query_row("SELECT body FROM project_memory WHERE id=1", [], |r| {
            r.get(0)
        })?,
    )
}
fn memory_write(file: &Path, text: &str) -> Result<()> {
    ensure!(text.chars().count() <= 3000, "工程记忆最多 3000 字");
    fs::create_dir_all(file.parent().context("缺少存储目录")?)?;
    let db = Connection::open(file)?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS project_memory(id INTEGER PRIMARY KEY,body TEXT NOT NULL)",
    )?;
    db.execute("INSERT OR REPLACE INTO project_memory VALUES(1,?1)", [text])?;
    Ok(())
}
#[test]
fn memory_is_opt_in_and_bound_to_one_project() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let f = tmp.path().join("a.sqlite3");
    assert!(memory_read(&f)?.is_empty() && !f.exists());
    memory_write(&f, "角色甲 · 保留围巾")?;
    assert!(memory_read(&tmp.path().join("b.sqlite3"))?.is_empty());
    assert_eq!(memory_read(&f)?, "角色甲 · 保留围巾");
    memory_write(&f, "")?;
    assert_eq!(memory_read(&f)?, "");
    Ok(())
}
impl Chat {
    pub(in crate::desktop) fn attach(&mut self, path: &Path) {
        self.production = Default::default();
        self.sessions = vec![Session::default()];
        self.active = 0;
        self.store = Store::default();
        self.store.project = path.to_owned();
        self.error.clear();
        if path.as_os_str().is_empty() {
            return;
        }
        let result = (|| -> Result<()> {
            let root = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("缺少本地用户目录")?);
            self.store.path = Some(location(&root, path)?);
            if let Some(file) = &self.store.path {
                self.store.memory = memory_read(&file.with_extension("memory.sqlite3"))?;
                self.store.draft_memory = self.store.memory.clone();
            }
            self.restore()
        })();
        if let Err(err) = result {
            self.store.error = format!("无法加载本地会话：{err}");
        }
    }
    fn restore(&mut self) -> Result<()> {
        let path = self.store.path.as_ref().context("请先保存工程")?;
        let legacy = path.with_extension("json");
        if !path.try_exists()? && !legacy.try_exists()? {
            return Ok(());
        }
        self.store.enabled = true;
        ensure!(
            self.config_error.is_empty(),
            "请先修复模型配置并重新打开工程"
        );
        if !path.try_exists()? {
            ensure!(fs::metadata(&legacy)?.len() <= LIMIT as u64, "旧存档过大");
            let archive: Archive = serde_json::from_slice(&fs::read(&legacy)?)?;
            ensure!(
                archive.version == 1
                    && archive.active < archive.sessions.len()
                    && archive.scope == scope(&self.cfg),
                "旧会话配置或版本不匹配"
            );
            self.sessions = archive.sessions;
            for session in &mut self.sessions {
                session.usage.from_legacy();
            }
            self.active = archive.active;
            self.write_archive()?;
            // Only retire the original after committing the complete database.
            fs::remove_file(legacy)?;
            return Ok(());
        }
        let mut conn =
            Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let tx = conn.transaction()?;
        let (model, active, revision) = tx.query_row(
            "SELECT scope,active,revision FROM state WHERE version=1 AND id=1",
            [],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )?;
        ensure!(
            model == scope(&self.cfg),
            "模型配置已变化，未恢复旧会话。关闭本地保存可删除旧存档"
        );
        let mut sessions = vec![];
        let mut selected = None;
        let modern = tx.table_exists(None, "metering")?;
        let mut query = tx.prepare(if modern {
            "SELECT s.id,input,output,requests,estimated,last_input,total,cached,cache_reports,unknown,legacy FROM sessions s LEFT JOIN metering m ON s.id=m.session ORDER BY s.id"
        }else{"SELECT id,input,output,requests,estimated,last_input FROM sessions ORDER BY id"})?;
        let mut turns =
            tx.prepare("SELECT task,note,failed,replies FROM turns WHERE session=? ORDER BY seq")?;
        let mut histories = tx.prepare("SELECT scene,messages FROM histories WHERE session=?")?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            if id == active {
                selected = Some(sessions.len());
            }
            let mut session = Session {
                usage: Usage {
                    input: u64::try_from(row.get::<_, i64>(1)?)?,
                    output: u64::try_from(row.get::<_, i64>(2)?)?,
                    requests: u64::try_from(row.get::<_, i64>(3)?)?,
                    estimated: u64::try_from(row.get::<_, i64>(4)?)?,
                    last_input: u64::try_from(row.get::<_, i64>(5)?)?,
                    ..Default::default()
                },
                ..Default::default()
            };
            if modern && row.get::<_, Option<i64>>(6)?.is_some() {
                let u = &mut session.usage;
                u.total = row.get::<_, i64>(6)?.try_into()?;
                u.cached = row.get::<_, i64>(7)?.try_into()?;
                u.cache_reports = row.get::<_, i64>(8)?.try_into()?;
                u.unknown = row.get::<_, i64>(9)?.try_into()?;
                u.legacy = row.get::<_, i64>(10)?.try_into()?;
                ensure!(u.unknown <= u.requests, "用量记录无效");
            } else {
                session.usage.from_legacy();
            }
            let mut records = turns.query([id])?;
            while let Some(r) = records.next()? {
                session.turns.push(Turn {
                    task: r.get(0)?,
                    note: r.get(1)?,
                    failed: r.get(2)?,
                    replies: serde_json::from_str(&r.get::<_, String>(3)?)?,
                });
            }
            let mut records = histories.query([id])?;
            while let Some(r) = records.next()? {
                session
                    .histories
                    .insert(r.get(0)?, serde_json::from_str(&r.get::<_, String>(1)?)?);
            }
            session.saved = Some((id, session.turns.len()));
            sessions.push(session);
        }
        self.active = selected.context("会话索引无效")?;
        self.sessions = sessions;
        self.store.revision = Some(revision);
        Ok(())
    }
    fn write_archive(&mut self) -> Result<()> {
        let path = self.store.path.as_ref().context("请先保存工程")?;
        fs::create_dir_all(path.parent().context("会话目录无效")?)?;
        let fresh = self.store.revision.is_none();
        ensure!(fresh != path.try_exists()?, "会话存档已变化，请重开工程");
        let mut conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_millis(150))?;
        conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA secure_delete=ON;")?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if fresh {
            tx.execute_batch("CREATE TABLE state(id INTEGER PRIMARY KEY CHECK(id=1),version INTEGER,scope TEXT,active INTEGER,revision TEXT);
            CREATE TABLE sessions(id INTEGER PRIMARY KEY,input INTEGER,output INTEGER,requests INTEGER,estimated INTEGER,last_input INTEGER);
            CREATE TABLE turns(session INTEGER REFERENCES sessions ON DELETE CASCADE, seq INTEGER,task TEXT,note TEXT,failed INTEGER,replies TEXT,PRIMARY KEY(session,seq));
            CREATE TABLE histories(session INTEGER REFERENCES sessions ON DELETE CASCADE,scene TEXT,messages TEXT,PRIMARY KEY(session,scene));")?;
        } else {
            let current: String = tx.query_row(
                "SELECT revision FROM state WHERE id=1 AND version=1",
                [],
                |r| r.get(0),
            )?;
            ensure!(
                Some(&current) == self.store.revision.as_ref(),
                "其他窗口已修改会话，请重开工程"
            );
        }
        tx.execute_batch("CREATE TABLE IF NOT EXISTS metering(session INTEGER PRIMARY KEY REFERENCES sessions ON DELETE CASCADE,total INTEGER,cached INTEGER,cache_reports INTEGER,unknown INTEGER,legacy INTEGER);")?;
        let mut ids = Vec::new();
        for session in &self.sessions {
            let (id, start) = if let Some(saved) = session.saved.filter(|_| !fresh) {
                saved
            } else {
                tx.execute("INSERT INTO sessions DEFAULT VALUES", [])?;
                (tx.last_insert_rowid(), 0)
            };
            ids.push(id);
            if !fresh && session.saved.is_some() && session.turns.len() == start {
                continue;
            }
            let u = &session.usage;
            tx.execute("UPDATE sessions SET input=?,output=?,requests=?,estimated=?,last_input=? WHERE id=?",params![i64::try_from(u.input)?,i64::try_from(u.output)?,i64::try_from(u.requests)?,i64::try_from(u.estimated)?,i64::try_from(u.last_input)?,id])?;
            tx.execute(
                "INSERT OR REPLACE INTO metering VALUES(?,?,?,?,?,?)",
                params![
                    id,
                    i64::try_from(u.total)?,
                    i64::try_from(u.cached)?,
                    i64::try_from(u.cache_reports)?,
                    i64::try_from(u.unknown)?,
                    i64::try_from(u.legacy)?
                ],
            )?;
            for (seq, t) in session.turns.iter().enumerate().skip(start) {
                tx.execute(
                    "INSERT INTO turns VALUES(?,?,?,?,?,?)",
                    params![
                        id,
                        i64::try_from(seq)?,
                        t.task,
                        t.note,
                        t.failed,
                        serde_json::to_string(&t.replies)?
                    ],
                )?;
            }
            for (scene, messages) in &session.histories {
                tx.execute("INSERT INTO histories VALUES(?,?,?) ON CONFLICT(session,scene) DO UPDATE SET messages=excluded.messages WHERE messages<>excluded.messages",params![id,scene,serde_json::to_string(messages)?])?;
            }
        }
        let existing = tx
            .prepare("SELECT id FROM sessions")?
            .query_map([], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for id in existing {
            if !ids.contains(&id) {
                tx.execute("DELETE FROM sessions WHERE id=?", [id])?;
            }
        }
        let revision = crate::editor::uid();
        tx.execute(
            "INSERT OR REPLACE INTO state VALUES(1,1,?,?,?)",
            params![scope(&self.cfg), ids[self.active], revision],
        )?;
        tx.commit()?;
        for (s, id) in self.sessions.iter_mut().zip(ids) {
            s.saved = Some((id, s.turns.len()));
        }
        self.store.revision = Some(revision);
        Ok(())
    }
    pub(super) fn persist(&mut self) {
        if self.store.enabled
            && self.store.error.is_empty()
            && let Err(err) = self.write_archive()
        {
            self.store.error = format!("保存失败：{err}");
        }
    }
    fn disable(&mut self) -> Result<()> {
        let path = self.store.path.as_ref().context("没有工程路径")?;
        if path.try_exists()? {
            fs::remove_file(path)?;
        }
        let legacy = path.with_extension("json");
        if legacy.try_exists()? {
            fs::remove_file(legacy)?;
        }
        self.store.revision = None;
        self.store.enabled = false;
        self.store.error.clear();
        Ok(())
    }
    pub(super) fn memory(&self) -> &str {
        &self.store.memory
    }
    pub(super) fn local_controls(&mut self, ui: &mut Ui, locked: bool) {
        ui.horizontal_wrapped(|ui|{
            let mut on=self.store.enabled;
            if ui.add_enabled(!locked && self.store.path.is_some(),e::Checkbox::new(&mut on,"本机保存会话")).on_hover_text("按工程路径以未加密 SQLite 保存历史、思考、工具记录和用量。关闭会删除本地存档，保留当前窗口内容。").changed(){
                if on {self.store.enabled=true;self.persist();}
                else if crate::dialog::confirm("关闭本机保存", "删除本工程的本地会话存档？当前窗口的对话仍会保留。") && let Err(err)=self.disable(){self.store.error=err.to_string();}
            }
            let u=&self.sessions[self.active].usage;
            let cache=if u.cache_reports==0{"未上报".into()}else{format!("{}（{} 次有缓存明细）",u.cached,u.cache_reports)};
            let last=if u.requests==u.unknown{"未知".into()}else{u.last_input.to_string()};
            ui.add(e::Label::new(u.label()).truncate()).on_hover_text(format!("当前会话 · 服务端已上报 {} 次，未上报 {} 次\n输入 {} · 输出 {} · 总计 {}\n缓存命中（已含在输入中）：{}\n最近上报的输入：{} / 上限 {}\n旧版混合统计已排除 {} 次。中断的请求可能未计入。",u.requests-u.unknown,u.unknown,u.input,u.output,u.total,cache,last,self.cfg.limit,u.legacy));
            if ui.add_enabled(!locked,e::Button::new("清空").frame(false)).clicked() && crate::dialog::confirm("清空当前对话", "删除当前对话历史及其用量？不撤销工程修改。") {
                self.sessions.remove(self.active);if self.sessions.is_empty(){self.sessions.push(Session::default());}self.active=self.active.min(self.sessions.len()-1);self.persist();
            }
        });
        if let Some(file) = self
            .store
            .path
            .as_ref()
            .map(|p| p.with_extension("memory.sqlite3"))
        {
            e::CollapsingHeader::new(if self.store.memory.is_empty(){"工程记忆"}else{"工程记忆 · 已启用"}).id_salt(("project-memory",&file)).show(ui,|ui|{
               ui.weak("独立于聊天记录保存在本机。保存后随本工程的新任务发送给模型，包括 MCP 委托。请勿填写密钥。");
               ui.add_enabled_ui(!locked,|ui|{
                   ui.add(e::TextEdit::multiline(&mut self.store.draft_memory).char_limit(3000).desired_rows(3).desired_width(f32::INFINITY).hint_text("人物关系、素材 ID、风格偏好、制作规范…"));
                   ui.horizontal(|ui|{
                       let save=ui.button("保存并启用").clicked();
                       let clear=ui.button("清除").clicked();
                       if save || clear{
                           let text=if clear{String::new()}else{self.store.draft_memory.trim().to_owned()};
                           match memory_write(&file,&text){
                               Ok(())=>{self.store.draft_memory=text.clone();self.store.memory=text;},
                               Err(err)=>self.store.error=err.to_string()
                           }
                       }
                   });
               });
           });
        }
        if !self.store.error.is_empty() {
            ui.colored_label(C::LIGHT_RED, &self.store.error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn totals_exclude_unreported_and_legacy_estimates() {
        let mut u = Usage {
            estimated: 1,
            requests: 2,
            input: 500,
            ..Default::default()
        };
        u.from_legacy();
        assert_eq!(u.legacy, 2);
        assert_eq!(u.input, 0);
        u.record("null");
        assert_eq!(u.label(), "用量未知");
        u.record(r#"{"input":10,"output":4,"total":16,"cached":3}"#);
        assert_eq!((u.requests, u.unknown, u.total, u.cached), (2, 1, 16, 3));
        assert_eq!(u.label(), "16 tokens（部分）");
    }
    #[test]
    fn project_history_is_sqlite_and_opt_in() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let file = tmp.path().join("示例.aaproj");
        fs::write(&file, [])?;
        let path = location(tmp.path(), &file)?;
        let other = tmp.path().join("other.aaproj");
        fs::write(&other, [])?;
        assert_ne!(path, location(tmp.path(), &other)?);
        let mut chat = Chat {
            sessions: vec![Session::default(), Session::default()],
            active: 1,
            ..Default::default()
        };
        chat.store.path = Some(path.clone());
        chat.cfg.key = "test-credential".into();
        let s = chat.current();
        s.work = true;
        s.draft = "unsent".into();
        s.usage
            .record(r#"{"input":23,"output":7,"total":30,"cached":9}"#);
        s.histories.insert(
            "scene".into(),
            vec![json!({"role":"user","content":"private prompt"})],
        );
        chat.persist();
        assert!(!path.exists());
        chat.store.enabled = true;
        chat.persist();
        let bytes = fs::read(&path)?;
        assert!(bytes.starts_with(b"SQLite format 3"));
        let plain = String::from_utf8_lossy(&bytes);
        assert!(!plain.contains("test-credential") && !plain.contains("unsent"));
        chat.current().turns.push(Turn {
            task: "一".into(),
            note: String::new(),
            failed: false,
            replies: vec![Row {
                answer: "二".into(),
                ..Default::default()
            }],
        });
        chat.persist();
        let mut next = Chat::default();
        next.store.path = Some(path.clone());
        next.restore()?;
        assert_eq!(next.active, 1);
        assert!(!next.current().work);
        assert_eq!(next.current().usage.input, 23);
        assert_eq!(next.current().usage.cached, 9);
        assert_eq!(next.current().usage.total, 30);
        assert_eq!(
            next.current().histories["scene"][0]["content"],
            "private prompt"
        );
        assert_eq!(next.current().turns[0].replies[0].answer, "二");
        let mut second = Chat::default();
        second.store.path = Some(location(tmp.path(), &other)?);
        second.store.enabled = true;
        second.sessions = vec![Session::default()];
        second
            .current()
            .usage
            .record(r#"{"input":2,"output":3,"total":5}"#);
        second.persist();
        let mut reopened = Chat::default();
        reopened.store.path = second.store.path.clone();
        reopened.restore()?;
        assert_eq!(reopened.current().usage.total, 5);
        assert!(reopened.current().histories.is_empty());
        reopened.store.path = Some(path.clone());
        reopened.restore()?;
        assert_eq!(reopened.current().usage.total, 30);
        next.sessions.remove(1);
        next.active = 0;
        next.write_archive()?;
        assert!(chat.write_archive().is_err());
        let db = Connection::open(&path)?;
        for table in ["turns", "histories"] {
            assert_eq!(
                db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                    .get::<_, i64>(0))?,
                0
            );
        }
        drop(db);
        next.cfg.model.push('2');
        assert!(next.restore().is_err());
        fs::write(&path, b"invalid")?;
        assert!(next.restore().is_err());
        next.disable()?;
        assert!(!path.exists());
        Ok(())
    }
}

#[test]
fn migrate_legacy_chat() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("demo.sqlite3");
    let legacy = path.with_extension("json");
    let mut chat = Chat::default();
    chat.store.path = Some(path.clone());
    fs::write(
        &legacy,
        serde_json::to_vec(
            &json!({"version":1,"scope":scope(&chat.cfg),"active":0,"sessions":[{"turns":[{"task":"迁移","note":"","failed":false,"replies":[]}],"histories":{}}]}),
        )?,
    )?;
    chat.restore()?;
    assert!(!legacy.exists());
    assert!(path.exists());
    chat.restore()?;
    assert_eq!(chat.current().turns[0].task, "迁移");
    Ok(())
}
