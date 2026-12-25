//! Pending work and bounded history. Never replay requests automatically or serialize a service key.
use super::*;
use crate::automation::agent::config::protect;
use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
const MAX: u64 = 16 * 1024 * 1024;
#[derive(Serialize, Deserialize)]
struct Snapshot<H = VecDeque<Report>> {
    version: u8,
    #[serde(default)]
    history: H,
    #[serde(default)]
    output_dir: Option<PathBuf>,
    idle: u64,
    entries: Vec<(String, Saved)>,
    interrupted: Option<(String, Saved)>,
}
#[derive(Serialize, Deserialize, Clone)]
pub(super) enum Saved {
    Local(local::Job),
    Speech(
        PathBuf,
        usize,
        usize,
        Value,
        Option<usize>,
        Vec<(usize, Value)>,
        Vec<Group>,
        String,
    ),
    Preview(Value, String, Group),
    Matte(String, String, PathBuf, PathBuf),
    Asr(Profile, String, Option<PathBuf>),
    Video(video::Job, Profile),
}
#[derive(Serialize, Deserialize, Clone)]
pub(super) struct Group {
    service: Service,
    lines: Vec<(usize, u32, Value)>,
}
#[derive(Serialize, Deserialize, Clone)]
enum Service {
    Http,
    Local(String),
    Cloud(Profile),
}
fn scrub(p: &Profile) -> Profile {
    let mut p = p.clone();
    p.key.clear();
    p
}
fn reconnect(mut p: Profile, c: &Center) -> Result<Profile> {
    p.key = c
        .profiles
        .iter()
        .find(|v| v.name == p.name)
        .context("服务已删除")?
        .key
        .clone();
    Ok(p)
}
impl Group {
    fn capture(g: &SpeechGroup) -> Self {
        let service = match &g.provider {
            Provider::Approved(p) => Service::Cloud(scrub(p)),
            Provider::LocalCpu(repo) => Service::Local(repo.clone()),
            Provider::Http => Service::Http,
            Provider::ThirdPartyApi { .. } => {
                unreachable!("speech plans must resolve service profiles")
            }
        };
        Self {
            service,
            lines: g.lines.clone(),
        }
    }
    fn restore(self, c: &Center) -> Result<SpeechGroup> {
        ensure!(!self.lines.is_empty(), "配音任务为空");
        Ok(SpeechGroup {
            lines: self.lines,
            provider: match self.service {
                Service::Http => Provider::Http,
                Service::Local(repo) => Provider::LocalCpu(repo),
                Service::Cloud(p) => Provider::Approved(Box::new(reconnect(p, c)?)),
            },
        })
    }
}
impl Saved {
    pub(super) fn capture(w: &Work) -> Self {
        match w {
            Work::Speech(s) => Self::Speech(
                s.path.clone(),
                s.ep,
                s.sc,
                s.scene.clone(),
                s.index,
                s.blocks.clone(),
                s.groups.iter().map(Group::capture).collect(),
                s.endpoint.clone(),
            ),
            Work::Preview(cfg, url, g) => {
                Self::Preview(cfg.clone(), url.clone(), Group::capture(g))
            }
            Work::Local(job) => Self::Local(job.clone()),
            Work::Matte(m, i, o) => {
                Self::Matte(m.repo.clone(), m.revision.clone(), i.clone(), o.clone())
            }
            Work::Asr(p, url, f) => Self::Asr(scrub(p), url.clone(), f.clone()),
            Work::Video(job, p) => Self::Video(job.clone(), scrub(p)),
        }
    }
    pub(super) fn restore(self, c: &Center) -> Result<Work> {
        Ok(match self {
            Self::Speech(path, ep, sc, scene, index, blocks, groups, endpoint) => {
                Work::Speech(Speech {
                    path,
                    ep,
                    sc,
                    scene,
                    index,
                    blocks,
                    groups: groups
                        .into_iter()
                        .map(|g| g.restore(c))
                        .collect::<Result<_>>()?,
                    endpoint,
                })
            }
            Self::Preview(cfg, url, g) => Work::Preview(cfg, url, g.restore(c)?),
            Self::Local(job) => Work::Local(job),
            Self::Matte(repo, revision, i, o) => Work::Matte(
                c.entries
                    .iter()
                    .flatten()
                    .find(|m| m.repo == repo && m.revision == revision && m.adapter == "modnet")
                    .context("抠图模型版本已变更")?
                    .clone(),
                i,
                o,
            ),
            Self::Asr(p, url, f) => Work::Asr(Box::new(reconnect(p, c)?), url, f),
            Self::Video(job, p) => {
                let profile = c
                    .profiles
                    .iter()
                    .find(|current| current.video() && scrub(current) == p)
                    .context("视频服务配置已改变")?;
                Work::Video(job, Box::new(profile.clone()))
            }
        })
    }
}
pub(super) struct Store {
    _lock: File,
    path: PathBuf,
    active: Option<(String, Saved)>,
}
impl Store {
    fn open(root: PathBuf) -> Result<Self> {
        fs::create_dir_all(&root)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join("queue.lock"))?;
        lock.try_lock().context("另一个编辑器占用队列")?;
        Ok(Self {
            _lock: lock,
            path: root.join("queue-v1.dat"),
            active: None,
        })
    }
    fn read(&self) -> Result<Option<Snapshot>> {
        if !self.path.try_exists()? {
            return Ok(None);
        }
        ensure!(self.path.metadata()?.len() <= MAX + 65536, "恢复文件过大");
        let snapshot: Snapshot =
            serde_json::from_slice(&protect(&mut fs::read(&self.path)?, false)?)?;
        ensure!(snapshot.version == 1, "不支持的队列版本");
        Ok(Some(snapshot))
    }
    fn write(
        &self,
        entries: &VecDeque<Entry>,
        history: &VecDeque<Report>,
        output_dir: Option<PathBuf>,
    ) -> Result<()> {
        let mut snapshot = Snapshot {
            version: 1,
            history: Vec::new(),
            output_dir,
            idle: resident::timeout(),
            interrupted: self.active.clone(),
            entries: entries
                .iter()
                .map(|e| (e.name.clone(), Saved::capture(&e.work)))
                .collect(),
        };
        // Pending work takes precedence over older reports at the size limit.
        let mut budget = (MAX as usize).saturating_sub(serde_json::to_vec(&snapshot)?.len());
        for item in history.iter().take(50) {
            let size = serde_json::to_vec(item)?.len() + 1;
            if size > budget {
                break;
            }
            budget -= size;
            snapshot.history.push(item);
        }
        let mut bytes = serde_json::to_vec(&snapshot)?;
        ensure!(bytes.len() as u64 <= MAX, "队列快照超过 16 MiB");
        let tmp = tempfile::NamedTempFile::new_in(self.path.parent().unwrap())?;
        fs::write(tmp.path(), protect(&mut bytes, true)?)?;
        tmp.as_file().sync_all()?;
        tmp.persist(&self.path)?;
        Ok(())
    }
}
impl Queue {
    pub(super) fn persist(&mut self) {
        if let Some(store) = &self.store {
            self.warning = match store.write(&self.pending, &self.history, self.output_dir.clone())
            {
                Ok(()) => String::new(),
                Err(e) => format!("保存队列失败：{e:#}"),
            };
        }
    }
    pub(super) fn checkpoint(&mut self, e: Option<&Entry>) {
        if let Some(store) = &mut self.store {
            store.active = e.map(|v| (v.name.clone(), Saved::capture(&v.work)));
        }
        self.persist();
    }
}
impl Center {
    pub(in crate::desktop::models) fn restore_queue(&mut self) {
        if std::env::var_os("ANIMATION_AGENT_SMOKE").is_some() {
            return;
        }
        let result = std::env::var_os("LOCALAPPDATA")
            .context("缺少用户目录")
            .and_then(|dir| self.restore_from(PathBuf::from(dir).join("AnimationAgent/AI")));
        if let Err(e) = result {
            self.queue.warning = format!("仅本次会话可用：{e:#}");
        }
    }
    fn restore_from(&mut self, dir: PathBuf) -> Result<()> {
        let store = Store::open(dir)?;
        if let Some(snapshot) = store.read()? {
            #[cfg(not(test))]
            resident::configure(snapshot.idle);
            self.queue.output_dir = snapshot.output_dir;
            self.queue.history = snapshot.history;
            let interrupted = snapshot.interrupted.into_iter().map(|(n, w)| {
                (
                    format!(
                        "[中断，先核对是否已扣费] {}",
                        n.trim_start_matches("[中断，先核对是否已扣费] ")
                    ),
                    w,
                )
            });
            for (name, work) in interrupted.chain(snapshot.entries) {
                match work.restore(self) {
                    Ok(work) => self.queue.pending.push_back(Entry { name, work }),
                    Err(e) => self.queue.history.push_front(Report {
                        elapsed_ms: None,
                        job: None,
                        files: vec![],
                        review: Default::default(),
                        name,
                        ok: false,
                        message: format!("未恢复：{e:#}"),
                        source: None,
                    }),
                }
            }
            self.queue.history.truncate(50);
            self.queue.restored = !self.queue.pending.is_empty();
        }
        self.queue.store = Some(store);
        Ok(())
    }
}
#[cfg(all(test, windows))]
#[test]
fn checkpoint_recovers_paused_without_api_keys() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut c = Center::default();
    let mut profile = PLATFORMS[0].instance();
    profile.name = "demo".into();
    profile.key = "test-secret-only".into();
    c.profiles.push(profile.clone());
    c.restore_from(dir.path().into())?;
    c.queue.output_dir = Some(dir.path().join("结果"));
    c.enqueue_asr(profile.clone(), None);
    c.queue.remaining = 1;
    assert!(c.queue.next().is_some());
    c.queue.finish(false, "test-secret-only".into());
    let completed = c.queue.store.as_ref().unwrap().read()?.unwrap();
    assert!(completed.interrupted.is_none());
    assert!(completed.history[0].elapsed_ms.is_some());
    assert!(completed.history[0].message.is_empty());
    assert!(completed.history[0].job.is_none());
    c.enqueue_asr(profile.clone(), None);
    c.queue.remaining = 1;
    assert!(c.queue.next().is_some());
    c.enqueue_asr(profile.clone(), None);
    let s = c.queue.store.as_ref().unwrap().read()?.unwrap();
    assert!(!serde_json::to_string(&s)?.contains("test-secret-only"));
    assert!(Store::open(dir.path().into()).is_err());
    drop(c);
    let mut restored = Center::default();
    restored.profiles.push(profile);
    restored.restore_from(dir.path().into())?;
    assert_eq!(restored.queue.output_dir, Some(dir.path().join("结果")));
    assert_eq!(restored.queue.pending.len(), 2);
    assert_eq!(restored.queue.history.len(), 1);
    assert!(restored.queue.next().is_none());
    assert!(restored.queue.restored);
    Ok(())
}
