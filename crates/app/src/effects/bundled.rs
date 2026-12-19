use super::*;
macro_rules! xml {
    ($name:literal) => {
        include_str!(concat!("../../../../effects/", $name, "/effect.xml"))
    };
}
macro_rules! gpu {
    ($name:literal) => {
        (
            $name,
            xml!($name),
            include_str!(concat!("../../../../effects/", $name, "/effect.wgsl")),
        )
    };
}
pub static PACKAGES: LazyLock<BTreeMap<&'static str, Arc<Plugin>>> = LazyLock::new(|| {
    [
        gpu!("invert"),
        gpu!("monochrome"),
        gpu!("soft_blur"),
        gpu!("cross_blur"),
        gpu!("node_lab"),
        gpu!("wave"),
        gpu!("ribbon"),
        gpu!("fragments"),
        gpu!("glow"),
        gpu!("motion_blur"),
        gpu!("petrify"),
        ("shake", xml!("shake"), ""),
        ("float", xml!("float"), ""),
        ("breathe", xml!("breathe"), ""),
        ("jelly", xml!("jelly"), ""),
        ("squash", xml!("squash"), ""),
        ("shatter", xml!("shatter"), ""),
    ]
    .into_iter()
    .map(|(name, xml, shader)| {
        let p = Plugin::parse(xml, shader)
            .unwrap_or_else(|e| panic!("invalid bundled effect {name}: {e:#}"));
        (name, Arc::new(p))
    })
    .collect()
});
pub fn legacy(id: &str) -> Option<&'static Plugin> {
    builtin(id)?;
    Some(&PACKAGES[id])
}
// Legacy sprites use the same kernels without a redundant texture resample.
// Never splice user-installed shaders into the main scene pipeline.
pub fn scene_shader() -> String {
    let mut src = String::from(include_str!("../render/scene.wgsl"));
    for name in [
        "wave",
        "ribbon",
        "fragments",
        "petrify",
        "glow",
        "motion_blur",
    ] {
        let (kernel, _) = PACKAGES[name]
            .wgsl
            .split_once("// AA package entry")
            .expect("missing shader boundary");
        src.push('\n');
        src.push_str(kernel);
    }
    src
}
pub fn trusted_loops(xml: &str, code: &str) -> bool {
    [gpu!("glow"), gpu!("motion_blur")]
        .iter()
        .any(|(_, x, c)| xml == x.replace("\r\n", "\n") && code == c.replace("\r\n", "\n"))
}
