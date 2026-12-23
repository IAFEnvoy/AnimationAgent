use super::*;
use sha2::{Digest, Sha256};
use wgpu::naga;

pub struct Param {
    pub key: String,
    pub label: String,
    pub slot: usize,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub options: Vec<String>,
}
impl Param {
    pub fn value(&self, q: &V, legacy: bool) -> f32 {
        let v = self
            .options
            .iter()
            .position(|s| s == st(q, &self.key))
            .map_or_else(
                || crate::timeline::n(q, &self.key, self.default),
                |i| i as f32,
            );
        if legacy {
            v
        } else {
            v.clamp(self.min, self.max)
        }
    }
}
#[derive(Clone, Copy)]
enum Number {
    Fixed(f32),
    Slot(usize),
}
impl Number {
    fn parse(value: &str, fields: &[Param], min: f32, max: f32) -> Result<Self> {
        if let Ok(n) = value.parse::<f32>() {
            ensure!((min..=max).contains(&n), "网格或扩边参数超出范围");
            Ok(Self::Fixed(n))
        } else {
            let f = fields
                .iter()
                .find(|f| f.key == value)
                .context("未知网格或扩边参数")?;
            Ok(Self::Slot(f.slot))
        }
    }
    fn value(self, v: &[f32]) -> f32 {
        match self {
            Self::Fixed(n) => n,
            Self::Slot(i) => v[i],
        }
    }
}
pub struct Geometry {
    pub padding: [f32; 2],
    pub grid: [u32; 2],
}
pub struct Plugin {
    pub profile: &'static str,
    pub kind: String,
    pub passes: usize,
    pub graph: graph::Graph,
    expanded: String,
    pub duration: Option<f32>,
    pub outputs: Vec<transform::Output>,
    segments: Number,
    density: f32,
    aspect: bool,
    padding: Number,
    extra: Option<Number>,
    pub id: String,
    pub name: String,
    pub version: String,
    pub digest: String,
    pub fields: Vec<Param>,
    pub(super) xml: String,
    pub(super) wgsl: String,
}
fn key(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 96
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
fn read(path: &Path, limit: u64) -> Result<String> {
    use std::io::Read;
    let file = fs::File::open(path).with_context(|| path.display().to_string())?;
    let mut text = String::new();
    file.take(limit + 1).read_to_string(&mut text)?;
    ensure!(text.len() as u64 <= limit, "插件文件过大");
    Ok(text)
}
impl Plugin {
    pub fn read(dir: &Path) -> Result<Self> {
        let xml = read(&dir.join("effect.xml"), 256 * 1024)?;
        let wgsl = if roxmltree::Document::parse(&xml)?
            .root_element()
            .attribute("kind")
            == Some("transform")
        {
            String::new()
        } else {
            read(&dir.join("effect.wgsl"), 65536)?
        };
        Self::load(&xml, &wgsl, Some(dir))
    }
    pub fn parse(xml: &str, wgsl: &str) -> Result<Self> {
        Self::load(xml, wgsl, None)
    }
    fn load(xml: &str, wgsl: &str, dir: Option<&Path>) -> Result<Self> {
        let xml = xml.replace("\r\n", "\n");
        let wgsl = wgsl.replace("\r\n", "\n");
        let doc = roxmltree::Document::parse(&xml)?;
        let root = doc.root_element();
        ensure!(root.attribute("api") == Some("1"), "仅支持特效 API 1");
        let profile = match root.attribute("profile").unwrap_or("basic") {
            "basic" => "basic",
            "extended" => "extended",
            "graph" => "graph",
            _ => anyhow::bail!("未知特效配置"),
        };
        let kind = root.attribute("kind").unwrap_or_default().to_string();
        let mut passes = root.attribute("passes").unwrap_or("1").parse::<usize>()?;
        let duration = root
            .attribute("duration")
            .map(str::parse::<f32>)
            .transpose()?;
        ensure!(
            duration.is_none_or(|d| (1.0..=600000.).contains(&d)),
            "时长无效"
        );
        ensure!(
            root.has_tag_name("effect")
                && (matches!(profile, "basic" | "extended")
                    && matches!(kind.as_str(), "pixel" | "mesh" | "transform")
                    || profile == "graph" && kind == "graph"),
            "未知特效接口"
        );
        ensure!(
            profile != "basic"
                || (kind == "pixel" && root.attribute("padding") == Some("0") && passes == 1),
            "basic 仅支持零扩边单遍像素效果"
        );
        ensure!(
            (1..=8).contains(&passes) && (kind == "pixel" || passes == 1),
            "像素效果可用 1 到 8 遍"
        );
        let graph = if profile == "graph" {
            ensure!(
                root.attribute("passes").is_none()
                    && root.attribute("padding").unwrap_or("0") == "0",
                "渲染图使用固定画布及显式节点"
            );
            let g = graph::Graph::parse(root, dir)?;
            passes = g.defaults.as_array().unwrap().len();
            g
        } else {
            graph::Graph::default()
        };
        let expanded = wgsl.clone();
        let id = root.attribute("id").unwrap_or_default().to_owned();
        let version = root.attribute("version").unwrap_or_default().to_owned();
        let name = root.attribute("name").unwrap_or_default().trim().to_owned();
        ensure!(
            key(&id) && id.contains('.') && key(&version) && !name.is_empty() && name.len() <= 128,
            "插件 ID、名称或版本无效"
        );
        let mut fields = Vec::<Param>::new();
        for tag in root.children().filter(|n| n.is_element()) {
            if profile == "graph" && !tag.has_tag_name("param") {
                continue;
            }
            if kind == "transform" && tag.has_tag_name("output") {
                continue;
            }
            let attr = |k: &str| tag.attribute(k).with_context(|| format!("缺少属性 {k}"));
            ensure!(
                tag.has_tag_name("param") && attr("type")? == "float",
                "仅支持 float 参数"
            );
            let field = Param {
                key: attr("key")?.to_owned(),
                label: attr("label")?.to_owned(),
                slot: attr("slot")?.parse()?,
                min: attr("min")?.parse()?,
                max: attr("max")?.parse()?,
                default: attr("default")?.parse()?,
                options: tag
                    .attribute("options")
                    .filter(|_| profile != "basic")
                    .map(|v| v.split(',').map(String::from).collect())
                    .unwrap_or_default(),
            };
            ensure!(
                key(&field.key)
                    && field.slot < 16
                    && !fields
                        .iter()
                        .any(|p| p.key == field.key || p.slot == field.slot),
                "参数名或槽位无效或重复"
            );
            ensure!(
                field.min.is_finite()
                    && field.max.is_finite()
                    && field.min < field.max
                    && (field.min..=field.max).contains(&field.default),
                "无效的参数范围"
            );
            ensure!(
                field.options.is_empty()
                    || (field.options.len() <= 32
                        && field.min == 0.
                        && field.max == (field.options.len() - 1) as f32
                        && field.default.fract() == 0.),
                "枚举范围无效"
            );
            fields.push(field)
        }
        let mut outputs = Vec::<transform::Output>::new();
        if kind == "transform" {
            ensure!(wgsl.is_empty(), "变换仅使用 XML");
            for tag in root.children().filter(|n| n.has_tag_name("output")) {
                let field = tag.attribute("field").context("缺少变换通道")?;
                ensure!(!outputs.iter().any(|o| o.field() == field), "变换通道重复");
                outputs.push(transform::Output::parse(
                    field,
                    tag.attribute("expr").context("缺少表达式")?,
                    &fields,
                )?);
            }
            ensure!(!outputs.is_empty(), "缺少变换输出");
        }
        let segments = Number::parse(
            root.attribute("segments").unwrap_or("16"),
            &fields,
            1.,
            128.,
        )?;
        let aspect = root.attribute("aspect") == Some("true");
        let density = root.attribute("density").unwrap_or("1").parse::<f32>()?;
        ensure!((1.0..=16.).contains(&density), "网格密度无效");
        let pad = root.attribute("padding").unwrap_or("0");
        let (x, y) = pad
            .split_once(',')
            .map_or((pad, None), |(a, b)| (a, Some(b)));
        let padding = Number::parse(x, &fields, 0., 512.)?;
        let extra = y.map(|v| Number::parse(v, &fields, 0., 512.)).transpose()?;
        let mut hash = Sha256::new();
        for text in [&xml, &wgsl] {
            hash.update((text.len() as u64).to_le_bytes());
            hash.update(text.as_bytes());
        }
        for pic in &graph.pictures {
            hash.update((pic.bytes.len() as u64).to_le_bytes());
            hash.update(&pic.bytes);
        }
        let mut fx = Self {
            graph,
            expanded,
            profile,
            kind,
            passes,
            duration,
            outputs,
            segments,
            density,
            aspect,
            padding,
            extra,
            id,
            name,
            version,
            digest: format!("{:x}", hash.finalize()),
            fields,
            xml,
            wgsl,
        };
        if fx.kind != "transform" && !fx.validate_shader()? {
            ensure!(profile != "basic", "basic 不支持循环或 discard");
            fx.expanded = graph::expand(&fx.wgsl)?;
            ensure!(
                fx.validate_shader()?,
                "仅支持可静态展开的 for 循环，禁止 discard"
            );
        }
        Ok(fx)
    }
    fn validate_shader(&self) -> Result<bool> {
        // The host owns both entry points and all resource bindings.
        let module =
            naga::front::wgsl::parse_str(&self.shader()).map_err(|e| anyhow::anyhow!("{e}"))?;
        ensure!(
            module.entry_points.len() == 2
                && module.global_variables.len()
                    == match self.profile {
                        "basic" => 2,
                        "graph" => 6,
                        _ => 3,
                    }
                && module.overrides.is_empty(),
            "不允许额外的入口、全局变量或 override"
        );
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .map_err(|e| anyhow::anyhow!("{e:?}"))?;
        Ok(module.functions.iter().all(|(_, f)| allowed(&f.body))
            || bundled::trusted_loops(&self.xml, &self.wgsl))
    }
    pub fn shader(&self) -> String {
        if self.profile == "basic" {
            return format!("{}\n{}", include_str!("../render/plugin.wgsl"), self.wgsl);
        }
        if self.profile == "graph" {
            return format!(
                "{}\n{}\n{}\n{}",
                include_str!("../render/abi2.wgsl"),
                include_str!("../render/graph.wgsl"),
                include_str!("../render/pixel.wgsl").replace("aa_sample(uv)", "aa_input(0u,uv)"),
                self.expanded
            );
        }
        let entry = if self.kind == "mesh" {
            include_str!("../render/mesh.wgsl")
        } else {
            include_str!("../render/pixel.wgsl")
        };
        format!(
            "{}\n{entry}\n{}",
            include_str!("../render/abi2.wgsl"),
            self.expanded
        )
    }
    pub fn params(&self) -> V {
        let mut q = json!({"type":PLUGIN,"pluginId":self.id,"pluginVersion":self.version,"digest":self.digest,"api":1,"profile":self.profile,"values":{}});
        if let Some(ms) = self.duration {
            q["duration"] = json!(ms);
        }
        for field in &self.fields {
            q["values"][&field.key] = json!(field.default);
        }
        q
    }
    fn values(&self, e: &V) -> [f32; 16] {
        let mut data = [0.; 16];
        for f in &self.fields {
            data[f.slot] = f.value(&e["_effectParams"]["values"], false);
        }
        data
    }
    pub fn geometry(&self, e: &V, w: f32, h: f32, pass: usize) -> Geometry {
        let data = self.values(e);
        let mut pad = self.padding.value(&data).abs().ceil();
        if let Some(y) = self.extra {
            pad = (self.padding.value(&data).abs().max(y.value(&data).abs())).floor() + 1.;
        }
        pad = if pass == 0 { pad.min(512.) } else { 0. };
        let cells = (self.segments.value(&data) * self.density).clamp(1., 128.);
        let dim = |v: f32| {
            if self.aspect {
                (cells * v / w.max(h)).round().max(1.) as u32
            } else {
                cells.round() as u32
            }
        };
        Geometry {
            padding: [pad, pad],
            grid: [dim(w), dim(h)],
        }
    }
    pub fn context(&self, e: &V, size: [u32; 2], logical: [f32; 2], pass: usize) -> [f32; 28] {
        use crate::timeline::n;
        let [w, h] = logical;
        let geo = self.geometry(e, w, h, pass);
        let mut data = [0.; 28];
        data[..4].copy_from_slice(&[
            size[0] as f32,
            size[1] as f32,
            n(e, "_seconds", 0.),
            n(e, "_progress", 0.),
        ]);
        data[4..20].copy_from_slice(&self.values(e));
        data[20..].copy_from_slice(&[
            pass as f32,
            self.passes as f32,
            geo.padding[0],
            geo.padding[1],
            geo.grid[0] as f32,
            geo.grid[1] as f32,
            w,
            h,
        ]);
        data
    }
}

fn allowed(block: &naga::Block) -> bool {
    use naga::Statement::*;
    block.iter().all(|s| match s {
        Loop { .. } | Kill => false,
        Block(nested) => allowed(nested),
        If { accept, reject, .. } => allowed(accept) && allowed(reject),
        Switch { cases, .. } => cases.iter().all(|c| allowed(&c.body)),
        _ => true,
    })
}
