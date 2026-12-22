use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
const IMAGE_LIMIT: usize = 32 * MB;

fn safe(path: &str) -> Result<()> {
    ensure!(path.len() <= 1024, "Lottie 路径过长");
    for part in path.split('/') {
        let device = part
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_ascii_uppercase();
        ensure!(
            !part.is_empty()
                && !part.ends_with(['.', ' '])
                && !part
                    .chars()
                    .any(|c| c.is_control() || "\\:?#%<>\"|*".contains(c))
                && !matches!(
                    device.as_str(),
                    "NUL" | "CON" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
                )
                && !["COM", "LPT"].iter().any(|prefix| device
                    .strip_prefix(prefix)
                    .is_some_and(|s| s.chars().count() == 1 && "0123456789¹²³".contains(s))),
            "Lottie 资源路径不安全：{path}"
        );
    }
    Ok(())
}
fn limited(reader: impl Read, limit: usize) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    reader.take((limit + 1) as u64).read_to_end(&mut data)?;
    ensure!(data.len() <= limit, "Lottie 资源超过大小限制");
    Ok(data)
}
pub(super) enum Source<'a> {
    Local(&'a Path),
    Package(zip::ZipArchive<Cursor<&'a [u8]>>),
}
impl Source<'_> {
    pub(super) fn image(&mut self, asset: &rasterlottie::Asset) -> Result<Vec<u8>> {
        let p = asset.path.as_deref().context("图片路径为空")?;
        if p.starts_with("data:image/") {
            let (head, data) = p.split_once(',').context("内嵌图片无效")?;
            ensure!(head.ends_with(";base64"), "仅支持 base64 图片");
            return Ok(STANDARD.decode(data)?);
        }
        let u = asset.base_path.as_deref().unwrap_or("");
        let p = p.strip_prefix("./").unwrap_or(p);
        safe(p)?;
        let u = u.strip_prefix("./").unwrap_or(u);
        let path = if u.is_empty() {
            p.to_owned()
        } else {
            format!("{}/{p}", u.strip_suffix('/').unwrap_or(u))
        };
        safe(&path)?;
        match self {
            Self::Local(json) => {
                let root = json
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or(Path::new("."))
                    .canonicalize()?;
                let mut file = root.clone();
                for part in path.split('/') {
                    file.push(part);
                    let meta = fs::symlink_metadata(&file)
                        .with_context(|| format!("找不到 Lottie 图片 {path}"))?;
                    ensure!(!meta.is_symlink(), "不允许图片符号链接");
                    #[cfg(windows)]
                    {
                        use std::os::windows::fs::MetadataExt;
                        ensure!(meta.file_attributes() & 0x400 == 0, "不允许图片重解析点");
                    }
                }
                let file = file.canonicalize()?;
                ensure!(
                    file.starts_with(&root) && file.is_file(),
                    "图片必须位于 JSON 目录内"
                );
                limited(fs::File::open(file)?, IMAGE_LIMIT)
            }
            Self::Package(zip) => {
                let suffix = path
                    .strip_prefix("images/")
                    .or_else(|| path.strip_prefix("i/"))
                    .unwrap_or(&path);
                let candidates = [
                    path.clone(),
                    format!("i/{suffix}"),
                    format!("images/{suffix}"),
                ];
                let key = candidates
                    .iter()
                    .find(|key| zip.index_for_name(key).is_some())
                    .with_context(|| format!("包内缺少图片 {path}"))?;
                limited(zip.by_name(key)?, IMAGE_LIMIT)
            }
        }
    }
}

pub(super) fn package(bytes: &[u8]) -> Result<(Source<'_>, Vec<(String, String)>, String)> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
    ensure!(zip.len() <= 256, "dotLottie 条目过多");
    let mut entries = BTreeMap::new();
    let mut total = 0u64;
    for i in 0..zip.len() {
        let file = zip.by_index(i)?;
        ensure!(!file.is_symlink(), "dotLottie 不允许链接");
        let name = file.name();
        safe(name.strip_suffix('/').unwrap_or(name))?;
        if file.is_dir() {
            continue;
        }
        total = total.saturating_add(file.size());
        ensure!(total <= 128 * MB as u64, "dotLottie 解压总量超限");
        if let Some(id) = name
            .strip_prefix("a/")
            .or_else(|| name.strip_prefix("animations/"))
            .and_then(|s| s.strip_suffix(".json"))
        {
            ensure!(
                !id.is_empty()
                    && !id.contains('/')
                    && entries.insert(id.to_owned(), name.to_owned()).is_none(),
                "dotLottie 动画 ID 无效或重复"
            );
        }
    }
    ensure!(!entries.is_empty(), "dotLottie 缺少动画");
    let mut list = vec![];
    let mut initial = String::new();
    if zip.index_for_name("manifest.json").is_some() {
        let m: V = serde_json::from_slice(&limited(zip.by_name("manifest.json")?, LIMIT)?)?;
        initial = m["initial"]["animation"]
            .as_str()
            .or_else(|| m["activeAnimationId"].as_str())
            .unwrap_or_default()
            .to_owned();
        if let Some(animations) = m["animations"].as_array() {
            for animation in animations {
                let id = st(animation, "id");
                let entry = entries
                    .remove(id)
                    .with_context(|| format!("清单动画缺失或重复：{id}"))?;
                list.push((id.to_owned(), entry));
            }
        }
    }
    list.extend(entries);
    Ok((Source::Package(zip), list, initial))
}
impl Batch {
    pub(in crate::project::imports) fn dot_lottie(
        &mut self,
        name: String,
        bytes: &[u8],
    ) -> Result<()> {
        let (mut source, list, initial) = package(bytes)?;
        let multi = list.len() > 1;
        let selected = list.iter().position(|(id, _)| id == &initial).unwrap_or(0);
        for (index, (id, entry)) in list.into_iter().enumerate() {
            let Source::Package(zip) = &mut source else {
                unreachable!()
            };
            let data = limited(zip.by_name(&entry)?, LIMIT)?;
            let title = if multi {
                format!("{name} / {id}")
            } else {
                name.clone()
            };
            self.lottie(title, &data, &mut source)
                .with_context(|| format!("dotLottie 动画 {id}"))?;
            self.items.last_mut().unwrap().checked = index == selected;
        }
        if multi {
            self.notices.push(format!(
                "{name} 含多个动画，已预选默认动画，可勾选其他动画。"
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_nonportable_components_before_io() {
        for path in [
            "",
            "/a",
            "./a",
            "a//b",
            "../file",
            "a/../b",
            r"..\file",
            r"\\host\share",
            "a/%2e%2e/file",
            "a/COM1.png",
            "NUL.txt",
            "a. /b",
            "c:/a",
            "https://host/a",
            "x:ads",
            "a\0b",
        ] {
            assert!(safe(path).is_err(), "{path:?}");
        }
        assert!(safe("images/角色 01.png").is_ok());
        assert!(safe(&"a".repeat(1025)).is_err());
    }
    #[test]
    fn bounded_reads_check_real_length() {
        assert!(limited(&b"abcd"[..], 3).is_err());
        assert_eq!(limited(&b"abc"[..], 3).unwrap(), b"abc");
    }
}
