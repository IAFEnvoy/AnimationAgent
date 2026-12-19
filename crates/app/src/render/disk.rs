//! Optional disposable GPU feedback snapshots. Loaded only by the preview worker.
use super::*;
use crate::package;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
};
const MAX: u64 = 64 << 20;
const BUDGET: u64 = 512 << 20;
const MAGIC: &[u8] = b"AAHIST01";
type History = HashMap<String, g::Texture>;

pub(super) struct Disk {
    dir: PathBuf,
    key: [u8; 32],
    files: BTreeMap<u64, PathBuf>,
}
pub(super) fn directory() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("AnimationAgent/cache/feedback-v1"))
}
fn entries(dir: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension().is_some_and(|x| x == "aafb")
                && p.file_stem().and_then(|s| s.to_str()).is_some_and(|s| {
                    s.len() == 81
                        && s.as_bytes()[64] == b'-'
                        && s.bytes()
                            .enumerate()
                            .all(|(i, b)| i == 64 || b.is_ascii_hexdigit())
                })
        })
}
pub(super) fn clear(dir: &Path) {
    for file in entries(dir) {
        let _ = fs::remove_file(file);
    }
}
fn prune(dir: &Path) {
    let mut files = entries(dir)
        .filter_map(|p| {
            let meta = p.metadata().ok()?;
            Some((meta.modified().ok()?, p, meta.len()))
        })
        .collect::<Vec<_>>();
    files.sort_by_key(|v| std::cmp::Reverse(v.0));
    let mut total = 0;
    for (i, (_, p, bytes)) in files.into_iter().enumerate() {
        total += bytes;
        if i >= 512 || total > BUDGET {
            let _ = fs::remove_file(p);
        }
    }
}
fn hex(key: &[u8]) -> String {
    use std::fmt::Write;
    key.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}
impl Disk {
    pub fn open(
        dir: PathBuf,
        root: &Path,
        p: &V,
        s: &V,
        r: &Renderer,
        adapter: &str,
    ) -> Result<Self> {
        let mut hash = Sha256::new();
        hash.update(MAGIC);
        static BUILD: std::sync::OnceLock<Option<V>> = std::sync::OnceLock::new();
        let build = BUILD
            .get_or_init(|| {
                let exe = std::env::current_exe().ok()?;
                let mut builds = vec![package::fingerprint(&exe).ok()?];
                if !cfg!(test) {
                    for name in ["aa_typography", "aa_audio", "aa_editor"] {
                        builds.push(
                            package::fingerprint(
                                &exe.with_file_name(libloading::library_filename(name)),
                            )
                            .unwrap_or(V::Null),
                        );
                    }
                }
                Some(V::Array(builds))
            })
            .as_ref()
            .context("无法识别程序版本")?;
        serde_json::to_writer(
            &mut hash,
            &(
                build,
                adapter,
                root,
                p,
                s,
                r.target.width(),
                r.target.height(),
                r.registry().plugins.keys().collect::<Vec<_>>(),
            ),
        )?;
        let mut refs = package::refs(p, Some(root), &Default::default())?;
        refs.extend(package::refs(s, Some(root), &Default::default())?);
        for url in refs {
            let path = resolve(root, &url)?;
            serde_json::to_writer(&mut hash, &(url, package::fingerprint(&path)?))?;
        }
        Self::index(dir, hash.finalize().into())
    }
    fn index(dir: PathBuf, key: [u8; 32]) -> Result<Self> {
        fs::create_dir_all(&dir)?;
        let prefix = hex(&key);
        let files = entries(&dir)
            .filter_map(|path| {
                let stem = path.file_stem()?.to_str()?;
                let tick =
                    u64::from_str_radix(stem.strip_prefix(&prefix)?.strip_prefix('-')?, 16).ok()?;
                Some((tick, path))
            })
            .collect();
        Ok(Self { dir, key, files })
    }
    pub fn restore(&mut self, r: &Renderer, start: u64, target: u64) -> Option<(u64, History)> {
        while let Some((&next, path)) = self.files.range(..=target).next_back() {
            if next <= start {
                return None;
            }
            if let Ok(history) = self.load(r, path, next) {
                return Some((next, history));
            }
            let _ = fs::remove_file(path);
            self.files.remove(&next);
        }
        None
    }
    fn load(&self, r: &Renderer, path: &Path, next: u64) -> Result<History> {
        let mut file = fs::File::open(path)?;
        let mut signature = [0; 32];
        file.read_exact(&mut signature)?;
        let mut data = Vec::new();
        flate2::read::ZlibDecoder::new(file.take(MAX + 1048576))
            .take(MAX + 1)
            .read_to_end(&mut data)?;
        ensure!(
            data.len() as u64 <= MAX && Sha256::digest(&data)[..] == signature,
            "检查点校验失败"
        );
        let mut data = &data[..];
        ensure!(data.strip_prefix(MAGIC).is_some(), "版本不匹配");
        data = &data[MAGIC.len()..];
        ensure!(data.starts_with(&self.key), "项目不匹配");
        data = &data[32..];
        ensure!(data.starts_with(&next.to_le_bytes()), "时间不匹配");
        data = &data[8..];
        fn number(buf: &mut &[u8]) -> Result<u32> {
            let mut x = [0; 4];
            buf.read_exact(&mut x)?;
            Ok(u32::from_le_bytes(x))
        }
        let mut history = History::new();
        while !data.is_empty() {
            let n = number(&mut data)? as usize;
            ensure!(
                (1..=4096).contains(&n) && history.len() < 1024 && data.len() >= n,
                "无效轨道"
            );
            let name = std::str::from_utf8(&data[..n])?.to_owned();
            data = &data[n..];
            let w = number(&mut data)?;
            let h = number(&mut data)?;
            ensure!(
                (1..=4096).contains(&w) && (1..=4096).contains(&h),
                "纹理尺寸无效"
            );
            let len = (w * h * 4) as usize;
            ensure!(
                data.len() >= len && !history.contains_key(&name),
                "纹理数据无效"
            );
            let t = texture(&r.device, w, h);
            r.queue.write_texture(
                t.as_image_copy(),
                &data[..len],
                g::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 4),
                    rows_per_image: None,
                },
                t.size(),
            );
            data = &data[len..];
            history.insert(name, t);
        }
        ensure!(!history.is_empty(), "空检查点");
        Ok(history)
    }
    pub fn save(&mut self, r: &Renderer, next: u64) -> Result<()> {
        let history = &r.filters.history;
        if history.is_empty()
            || history.len() > 1024
            || self.files.get(&next).is_some_and(|p| p.is_file())
        {
            return Ok(());
        }
        let mut data = MAGIC.to_vec();
        data.extend(self.key);
        data.extend(next.to_le_bytes());
        for (name, tex) in history {
            if name.len() > 4096
                || data.len() + 12 + name.len() + (tex.width() * tex.height() * 4) as usize
                    > MAX as usize
            {
                return Ok(());
            }
            data.extend((name.len() as u32).to_le_bytes());
            data.extend(name.as_bytes());
            data.extend(tex.width().to_le_bytes());
            data.extend(tex.height().to_le_bytes());
            data.extend(r.read_texture(tex)?);
        }
        let path = self
            .dir
            .join(format!("{}-{next:016x}.aafb", hex(&self.key)));
        let mut tmp = tempfile::NamedTempFile::new_in(&self.dir)?;
        tmp.write_all(&Sha256::digest(&data))?;
        let mut writer = flate2::write::ZlibEncoder::new(&mut tmp, flate2::Compression::fast());
        writer.write_all(&data)?;
        writer.finish()?;
        tmp.persist(&path)?;
        self.files.insert(next, path);
        prune(&self.dir);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plugin_disk_cache_invalidation() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let dir = root.join("cache");
        let p = json!({"meta":{"fps":25}});
        let scene = json!({"id":"s","setup":{"objects":[{"url":"sample.png"}]}});
        let path = root.join("sample.png");
        fs::write(&path, b"first")?;
        let mut r = Renderer::headless(13, 7)?;
        let open = |r: &Renderer, s: &V| Disk::open(dir.clone(), root, &p, s, r, "adapter");
        let mut d = open(&r, &scene)?;
        let tex = texture(&r.device, 13, 7);
        let raw = (0..13 * 7 * 4).map(|x| x as u8).collect::<Vec<_>>();
        r.queue.write_texture(
            tex.as_image_copy(),
            &raw,
            g::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(52),
                rows_per_image: None,
            },
            tex.size(),
        );
        r.filters.history.insert("track".into(), tex);
        d.save(&r, 25)?;
        let (_, h) = open(&r, &scene)?.restore(&r, 0, 25).unwrap();
        assert_eq!(r.read_texture(&h["track"])?, raw);
        assert!(open(&r, &scene)?.restore(&r, 0, 24).is_none());
        assert!(open(&r, &json!({"id":"changed"}))?.files.is_empty());
        assert!(
            Disk::open(dir.clone(), root, &p, &scene, &r, "other")?
                .files
                .is_empty()
        );
        fs::write(&path, b"other")?;
        assert!(open(&r, &scene)?.files.is_empty());
        fs::write(&path, b"first")?;
        let file = d.files[&25].clone();
        let mut bytes = fs::read(&file)?;
        bytes[0] ^= 1;
        fs::write(&file, bytes)?;
        assert!(open(&r, &scene)?.restore(&r, 0, 25).is_none());
        assert!(!file.exists());
        Ok(())
    }
}
