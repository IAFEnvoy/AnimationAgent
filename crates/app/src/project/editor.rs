use crate::timeline::st;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value as V, json};
use std::{
    collections::HashSet,
    fs::{self, File},
    hash::{Hash, Hasher},
    io::Write,
    path::Path,
};

pub fn load(path: &Path) -> Result<V> {
    crate::bridge::request("project", 0, &path)
}
pub(crate) fn load_local(path: &Path) -> Result<V> {
    let mut data = if crate::package::native(path) {
        crate::package::read_local(path)?
    } else {
        let bytes = fs::read(path)?;
        serde_json::from_slice(bytes.strip_prefix(&[239, 187, 191]).unwrap_or(&bytes))?
    };
    let v1 = !crate::package::native(path) && st(&data["meta"], "version").starts_with("1.");
    ensure!(
        (crate::package::native(path) && data["meta"]["version"] == "1.0.0")
            || v1
            || data["meta"]["version"]
                .as_str()
                .is_some_and(|v| v.starts_with("2.")),
        "需要 .anime 1.x 或 2.x 项目"
    );
    // The upstream 2.x loader gives legacy screenplays precedence over episode scenes.
    if data["episodes"].is_null() {
        data["episodes"] = json!([]);
    }
    let legacy = data["screenplays"].clone();
    for ep in data["episodes"]
        .as_array_mut()
        .context("episodes 必须为数组")?
    {
        let key = id(ep)?;
        if legacy[key]["scenes"].is_array() {
            ep["scenes"] = legacy[key]["scenes"].clone();
        }
        if ep["scenes"].is_null() {
            ep["scenes"] = json!([]);
        }
    }
    let mut seen = HashSet::new();
    for ep in data["episodes"].as_array().context("缺少 episodes")? {
        for s in ep["scenes"].as_array().context("缺少 scenes")? {
            ensure!(seen.insert(id(s)?), "场景 ID 重复");
        }
    }
    if v1 {
        for ep in data["episodes"].as_array_mut().unwrap() {
            for scene in ep["scenes"].as_array_mut().unwrap() {
                migrate_coordinates(scene);
            }
        }
        data["meta"]["version"] = json!("2.0.0");
        sync_legacy(&mut data)?;
    }
    Ok(data)
}
#[path = "coordinates.rs"]
mod coordinates;
use coordinates::migrate_coordinates;
pub fn id(v: &V) -> Result<&str> {
    v["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("需要非空 id")
}
pub fn scenes(p: &V) -> impl Iterator<Item = &V> {
    p["episodes"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|e| e["scenes"].as_array().into_iter().flatten())
}
pub fn scene<'a>(p: &'a V, key: &str) -> Result<&'a V> {
    scenes(p).find(|s| s["id"] == key).context("找不到场景")
}
pub fn version(s: &V) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    format!("{:016x}", h.finish())
}
pub fn summary(p: &V) -> V {
    json!({"name":p["meta"]["name"],"episodes":p["episodes"].as_array().unwrap().iter().map(|e|
        json!({"id":e["id"],"name":e["name"],"scenes":e["scenes"].as_array().unwrap().iter().map(|s|
            json!({"id":s["id"],"title":s["title"],"revision":version(s)})).collect::<Vec<_>>()})
    ).collect::<Vec<_>>()})
}
pub fn blank(key: &str, title: &str) -> V {
    json!({"id":key,"type":"scene_container","title":title,"setup":{"camera":{"x":3360,"y":1400,"width":1456,"height":819,"zoom":1},"objects":[],"renderChain":[]},"script":[]})
}
pub fn create(path: &Path) -> Result<()> {
    ensure!(
        crate::package::native(path) || path.extension().is_some_and(|e| e == "anime"),
        "需要 .aaproj 或 .anime 后缀"
    );
    let mut p = json!({"meta":{"name":"","resolution":{"w":1920,"h":1080},"fps":25,"version":"1.0.0"},"assets":{"backgrounds":[],"props":[],"sounds":[],"musics":[]},"expressions":{},"actors":[],"narrator":{"voice":{}},"sceneTemplates":[],"compositeCharacters":[],"customPresetAnimations":[],"episodes":[episode("episode_demo_001",1)]});
    p["meta"]["name"] = json!(path.file_stem().unwrap().to_string_lossy());
    p["episodes"][0]["scenes"] = json!([blank("scene_1", "开场"), blank("scene_2", "第二幕")]);
    if crate::package::native(path) {
        return crate::package::write(path, &p, None, false);
    }
    // FAA JSON uses upstream center coordinates from version 2 onward.
    p["meta"]["version"] = json!("2.0.0");
    crate::bridge::request("project", 5, &(path, p, false))
}

// The lock spans only the read/modify/rename operation, never a model request.
pub fn transact(
    path: &Path,
    root: Option<&Path>,
    change: impl FnOnce(&mut V) -> Result<()>,
) -> Result<()> {
    let path = path.canonicalize()?;
    let _lock = lock(&path)?;
    let mut p = load(&path)?;
    change(&mut p)?;
    sync_legacy(&mut p)?;
    if crate::package::native(&path) {
        return crate::package::write(&path, &p, root, true);
    }
    crate::bridge::request("project", 5, &(&path, p, true))
}
pub(crate) fn legacy(path: &Path, p: &V, replace: bool) -> Result<()> {
    if !replace {
        return Ok(File::create_new(path)?.write_all(&serde_json::to_vec_pretty(p)?)?);
    }
    let tmp = path.with_extension(format!("anime.{}.tmp", std::process::id()));
    let mut f = File::create_new(&tmp)?;
    let result = (|| -> Result<()> {
        f.write_all(&serde_json::to_vec_pretty(&p)?)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
pub fn commit(path: &Path, changes: &[(V, V)]) -> Result<()> {
    commit_media(path, changes, None)
}
pub fn commit_media(path: &Path, changes: &[(V, V)], root: Option<&Path>) -> Result<()> {
    commit_checked(path, changes, root, |_| Ok(()))
}
pub(crate) fn commit_checked(
    path: &Path,
    changes: &[(V, V)],
    root: Option<&Path>,
    check: impl FnOnce(&V) -> Result<()>,
) -> Result<()> {
    transact(path, root, |p| {
        check(p)?;
        let mut seen = HashSet::new();
        for (before, after) in changes {
            let key = id(before)?;
            ensure!(seen.insert(key) && id(after)? == key, "场景越界或重复");
            validate(after)?;
            let dst = p["episodes"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .flat_map(|e| e["scenes"].as_array_mut().unwrap())
                .find(|s| s["id"] == key)
                .context("场景已删除")?;
            ensure!(dst == before, "场景 {key} 已变更，请重新读取后再提交");
            *dst = after.clone();
        }
        Ok(())
    })
}
#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Title {
        text: String,
    },
    Narrate {
        id: String,
        text: String,
    },
    Dialogue {
        id: String,
        actor: String,
        text: String,
    },
    Text {
        id: String,
        text: String,
    },
    Action {
        block: String,
        action: V,
    },
    Remove {
        id: String,
    },
    SetScript {
        blocks: Vec<V>,
    },
    SetSetup {
        setup: V,
    },
}
pub(crate) fn validate(s: &V) -> Result<()> {
    ensure!(
        s["type"] == "scene_container"
            && s["title"].is_string()
            && s["setup"]["objects"].is_array()
            && s["setup"]["camera"].is_object(),
        "非法场景"
    );
    let mut seen = HashSet::new();
    for o in s["setup"]["objects"].as_array().unwrap() {
        ensure!(seen.insert(id(o)?), "重复对象");
    }
    let mut blocks = HashSet::new();
    for (i, b) in s["script"]
        .as_array()
        .context("缺少剧本")?
        .iter()
        .enumerate()
    {
        ensure!(
            blocks.insert(id(b).with_context(|| format!("script[{i}].id 必须是非空字符串"))?),
            "重复剧本块"
        );
        match b["type"].as_str() {
            Some("dialogue") => ensure!(
                b["text"].is_string()
                    && (st(b, "instanceId").is_empty() || seen.contains(st(b, "instanceId"))),
                "角色不存在或对白无效"
            ),
            Some("narration") => ensure!(b["text"].is_string(), "旁白无效"),
            Some("action") => ensure!(
                b["duration"].as_f64().is_some_and(|v| v >= 0.),
                "script[{i}].duration 必须是非负毫秒数"
            ),
            _ => bail!(
                "未知剧本块：script[{i}].type 只允许 dialogue / narration / action；补间、运镜放入 actions 数组"
            ),
        }
        for (j, a) in b["actions"]
            .as_array()
            .with_context(|| format!("script[{i}].actions 必须是数组，无动作填 []"))?
            .iter()
            .enumerate()
        {
            let path = || format!("script[{i}].actions[{j}]");
            id(a).with_context(|| format!("{}.id 必须是非空字符串", path()))?;
            for field in ["type", "target"] {
                ensure!(
                    a[field].is_string(),
                    "动作结构无效：{}.{field} 必须是字符串",
                    path()
                );
            }
            ensure!(
                a["slotIndex"].is_u64(),
                "动作结构无效：{}.slotIndex 必须是从 0 开始的非负整数，不是毫秒",
                path()
            );
        }
    }
    Ok(())
}
pub fn apply(src: &V, commands: Vec<Command>) -> Result<V> {
    ensure!(!commands.is_empty(), "命令为空");
    let mut s = src.clone();
    for c in commands {
        use Command::*;
        let blocks = s["script"].as_array_mut().context("缺少剧本")?;
        match c {
            Title { text } => s["title"] = json!(text),
            Narrate { id, text } => {
                blocks.push(json!({"id":id,"type":"narration","text":text,"actions":[]}))
            }
            Dialogue { id, actor, text } => blocks.push(
                json!({"id":id,"type":"dialogue","instanceId":actor,"text":text,"actions":[]}),
            ),
            Text { id, text } => {
                let b = blocks
                    .iter_mut()
                    .find(|b| b["id"] == id)
                    .context("找不到剧本块")?;
                ensure!(b["text"].is_string(), "仅支持旁白和对白");
                b["text"] = json!(text);
                b.as_object_mut().unwrap().remove("ttsConfig");
            }
            Action { block, action } => blocks
                .iter_mut()
                .find(|b| b["id"] == block)
                .context("找不到剧本块")?["actions"]
                .as_array_mut()
                .context("缺少动作")?
                .push(action),
            Remove { id } => {
                let n = blocks.len();
                blocks.retain(|b| b["id"] != id);
                ensure!(blocks.len() < n, "找不到剧本块");
            }
            SetScript { blocks } => s["script"] = json!(blocks),
            SetSetup { setup } => s["setup"] = setup,
        }
    }
    validate(&s)?;
    Ok(s)
}

pub fn uid() -> String {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    format!(
        "aa_{}_{}_{}_{}",
        std::process::id(),
        now(),
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        crate::bridge::domain()
    )
}
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
pub fn episode(key: &str, num: usize) -> V {
    json!({"id":key,"episodeNumber":num,"name":format!("第 {num} 集"),"scenes":[],"bgmTracks":[],"duration":0,"createdAt":now(),"modifiedAt":now(),"version":"1.0.0"})
}

pub fn sync_legacy(p: &mut V) -> Result<()> {
    if p["screenplays"].is_object() {
        for ep in p["episodes"].as_array().unwrap().clone() {
            let key = id(&ep)?;
            if p["screenplays"][key]["scenes"].is_array() {
                p["screenplays"][key]["scenes"] = ep["scenes"].clone();
            }
        }
    }
    Ok(())
}

pub fn lock(path: &Path) -> Result<File> {
    let lock = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.with_extension(if crate::package::native(path) {
            "aaproj.lock"
        } else {
            "anime.lock"
        }))?;
    lock.lock()?;
    Ok(lock)
}
