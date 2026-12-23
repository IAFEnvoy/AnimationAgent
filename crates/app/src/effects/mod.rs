//! Built-in executors keep the original timeline and shader ABI. Plugin packages
//! use a separate, versioned interface. Only installed packages enter this registry.
use crate::timeline::st;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value as V, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, RwLock},
};
mod bundled;
mod export;
mod graph;
pub mod links;
pub use export::Identity;
mod manifest;
pub use graph::{Input, ObjectInput, Plan};
mod transform;
pub use bundled::{legacy, scene_shader};
pub use manifest::Plugin;
pub const PLUGIN: &str = "aa_plugin";

pub struct Native {
    pub id: &'static str,
    pub name: &'static str,
    pub shader: u8,
    pub duration: Option<u32>,
}
const fn native(id: &'static str, name: &'static str, shader: u8, duration: Option<u32>) -> Native {
    Native {
        id,
        name,
        shader,
        duration,
    }
}
pub const BUILTINS: &[Native] = &[
    native("wave", "波浪", 5, None),
    native("ribbon", "飘带", 6, None),
    native("petrify", "石化", 7, Some(1000)),
    native("glow", "发光", 8, None),
    native("motion_blur", "运动模糊", 9, None),
    native("shatter", "破碎", 10, Some(1500)),
    native("shake", "抖动", 0, None),
    native("float", "漂浮", 0, None),
    native("breathe", "呼吸", 0, None),
    native("jelly", "果冻", 0, Some(1000)),
    native("squash", "挤压", 0, Some(1000)),
];
pub fn builtin(id: &str) -> Option<&'static Native> {
    BUILTINS.iter().find(|n| n.id == id)
}

#[derive(Default)]
pub struct Registry {
    pub plugins: BTreeMap<String, Arc<Plugin>>,
    pub errors: Vec<String>,
    pub users: Vec<(String, PathBuf, bool)>,
}
pub fn user_dir() -> Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").context("找不到 LOCALAPPDATA")?;
    Ok(PathBuf::from(base).join("AnimationAgent/effects"))
}
impl Registry {
    pub fn resolve(&self, q: &V) -> Result<&Plugin> {
        let id = st(q, "pluginId");
        let version = st(q, "pluginVersion");

        let fx = self
            .plugins
            .get(st(q, "digest"))
            .map(Arc::as_ref)
            .filter(|p| {
                p.id == id && p.version == version && q["api"] == 1 && q["profile"] == p.profile
            })
            .with_context(|| format!("缺少特效或内容不匹配 {id} v{version}"))?;
        Ok(fx)
    }
    fn register(&mut self, pixel: Arc<Plugin>) -> Result<()> {
        if self.plugins.contains_key(&pixel.digest) {
            return Ok(());
        }
        ensure!(
            !self
                .plugins
                .values()
                .any(|p| p.id == pixel.id && p.version == pixel.version),
            "{} v{} 存在不同内容，请更改版本号",
            pixel.id,
            pixel.version
        );
        self.plugins.insert(pixel.digest.clone(), pixel);
        Ok(())
    }
    pub(crate) fn scan(dir: Option<&Path>) -> Self {
        let mut result = Self::default();
        for fx in bundled::PACKAGES.values() {
            result
                .register(fx.clone())
                .expect("duplicate bundled effect");
        }
        let Some(dir) = dir else { return result };
        let mut paths = match fs::read_dir(dir) {
            Ok(entries) => entries
                .filter_map(|e| e.ok().map(|f| f.path()))
                .collect::<Vec<_>>(),
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    result.errors.push(e.to_string())
                }
                return result;
            }
        };
        paths.sort();
        for path in paths {
            if !path.is_dir()
                || path
                    .file_name()
                    .is_some_and(|s| s.to_string_lossy().starts_with('.'))
            {
                continue;
            }
            if let Err(e) = Plugin::read(&path).and_then(|p| {
                let enabled = !path.join("disabled").exists();
                let label = format!("{} v{}", p.name, p.version);
                if enabled {
                    result.register(Arc::new(p))?;
                }
                result.users.push((label, path.clone(), enabled));
                Ok(())
            }) {
                result.errors.push(format!("{} · {e:#}", path.display()));
            }
        }
        result
    }
    fn load() -> Self {
        if safe_mode() {
            return Self::scan(None);
        }
        Self::scan(user_dir().ok().as_deref())
    }
    pub fn check(&self, value: &V) -> Result<()> {
        visit(value, &mut |q| {
            let fx = self.resolve(q)?;
            if fx.profile == "graph" {
                fx.graph.plan(&q["nodes"])?;
            }
            Ok(())
        })
    }
}
pub fn visit(v: &V, f: &mut impl FnMut(&V) -> Result<()>) -> Result<()> {
    match v {
        V::Object(map) => {
            if v["trackType"] == "effect" && v["aaMuted"] == true {
                return Ok(());
            }
            if v["type"] == PLUGIN {
                f(v)?;
            }
            for child in map.values() {
                visit(child, f)?
            }
        }
        V::Array(a) => {
            for child in a {
                visit(child, f)?
            }
        }
        _ => {}
    }
    Ok(())
}
static BUNDLED_ONLY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn safe_mode() -> bool {
    BUNDLED_ONLY.load(std::sync::atomic::Ordering::Acquire)
}
pub(crate) fn bundled_only() {
    BUNDLED_ONLY.store(true, std::sync::atomic::Ordering::Release);
    reload();
}
static ACTIVE: LazyLock<RwLock<Arc<Registry>>> =
    LazyLock::new(|| RwLock::new(Arc::new(Registry::load())));
pub fn snapshot() -> Arc<Registry> {
    ACTIVE.read().unwrap().clone()
}
pub fn reload() {
    let next = Registry::load();
    *ACTIVE.write().unwrap() = Arc::new(next);
}
pub fn install(pixel: &Plugin) -> Result<()> {
    ensure!(!safe_mode(), "安全启动期间不能安装特效");
    let root = user_dir()?;
    install_into(pixel, &root)?;
    reload();
    snapshot().resolve(&pixel.params())?;
    Ok(())
}
pub(crate) fn install_into(pixel: &Plugin, root: &Path) -> Result<()> {
    let registry = Registry::scan(Some(root));
    if let Some(prev) = registry
        .plugins
        .values()
        .find(|p| p.id == pixel.id && p.version == pixel.version)
    {
        if prev.digest == pixel.digest {
            bail!("已安装此版本")
        }
        bail!("同版本内容不同，请为新版本设置独立版本号")
    }
    ensure!(
        !root.join(&pixel.digest).exists(),
        "已安装此版本，请在特效插件菜单启用"
    );
    fs::create_dir_all(root)?;
    let temp = tempfile::tempdir_in(root)?;
    fs::write(temp.path().join("effect.xml"), &pixel.xml)?;
    if !pixel.wgsl.is_empty() {
        fs::write(temp.path().join("effect.wgsl"), &pixel.wgsl)?;
    }
    for pic in &pixel.graph.pictures {
        fs::write(temp.path().join(&pic.file), &pic.bytes)?;
    }
    fs::rename(temp.path(), root.join(&pixel.digest))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plugin_v2_install_and_validate() -> Result<()> {
        let root = tempfile::tempdir()?;
        for name in ["float", "wave", "soft_blur"] {
            let p = &bundled::PACKAGES[name];
            let xml = p.xml.replace("org.animationagent.", "studio.example.");
            let fx = Plugin::parse(&xml, &p.wgsl)?;
            install_into(&fx, root.path())?;
            let registry = Registry::scan(Some(root.path()));
            let loaded = registry.resolve(&fx.params())?;
            assert_eq!(loaded.kind, p.kind);
            assert!(Plugin::parse(&xml.replace("api=\"1\"", "api=\"2\""), &p.wgsl).is_err());
        }
        let p = &bundled::PACKAGES["soft_blur"];
        for n in ["0", "9"] {
            assert!(
                Plugin::parse(
                    &p.xml.replace("passes=\"2\"", &format!("passes=\"{n}\"")),
                    &p.wgsl
                )
                .is_err()
            );
        }
        let p = &bundled::PACKAGES["float"];
        assert!(Plugin::parse(&p.xml.replace("phase", "unknown"), "").is_err());
        assert!(Plugin::parse(&p.xml.replace("phase", "+"), "").is_err());
        Ok(())
    }
    #[test]
    fn plugin_install_disable_and_version_conflict() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path();
        let fx = Plugin::read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../effects/sepia"))?;
        install_into(&fx, path)?;
        let registry = Registry::scan(Some(path));
        registry.resolve(&fx.params())?;
        assert!(install_into(&fx, path).is_err());
        let modified = Plugin::parse(&fx.xml, &format!("{}\n// changed", fx.wgsl))?;
        assert!(install_into(&modified, path).is_err());
        let marker = path.join(&fx.digest).join("disabled");
        fs::write(&marker, [])?;
        assert!(Registry::scan(Some(path)).resolve(&fx.params()).is_err());
        registry.resolve(&fx.params())?;
        fs::remove_file(marker)?;
        fs::create_dir(path.join("broken"))?;
        let updated = Registry::scan(Some(path));
        updated.resolve(&fx.params())?;
        assert_eq!(updated.errors.len(), 1);
        Ok(())
    }
}
