use super::*;
use std::io::Read;

#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjectInput {
    pub post: bool,
    pub id: String,
}

#[derive(Clone)]
pub enum Input {
    Source,
    Previous,
    Object(ObjectInput),
    Node(usize),
    Picture(usize),
}
pub struct Picture {
    pub file: String,
    pub bytes: Vec<u8>,
    pub pixels: image::RgbaImage,
}
#[derive(Default)]
pub struct Graph {
    pub pictures: Vec<Picture>,
    pub defaults: V,
    pub editable: bool,
    pub resources: Vec<String>,
}
#[derive(Default)]
pub struct Plan {
    pub nodes: Vec<Vec<Input>>,
    pub feedback: bool,
    pub settings: Vec<Settings>,
    pub slots: Vec<usize>,
}
pub struct Settings {
    pub size: Option<[u32; 2]>,
    pub scale: f32,
    pub op: u32,
    pub amount: f32,
}
impl Graph {
    pub fn parse(root: roxmltree::Node<'_, '_>, dir: Option<&Path>) -> Result<Self> {
        let mut graph = Self {
            editable: root.attribute("editable") == Some("true"),
            ..Default::default()
        };
        let mut nodes = vec![];
        let mut ids = std::collections::HashSet::from(["source"]);
        for tag in root
            .children()
            .filter(|n| n.is_element() && !n.has_tag_name("param"))
        {
            let id = tag.attribute("id").context("缺少节点 ID")?;
            ensure!(
                id.len() <= 48
                    && !id.is_empty()
                    && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    && ids.insert(id),
                "无效或重复的节点 ID"
            );
            match tag.tag_name().name() {
                "texture" => {
                    let i = graph.pictures.len();
                    ensure!(i < 4, "最多四张 PNG");
                    let file = format!("texture_{id}.png");
                    let path = dir.context("纹理需要插件目录")?.join(&file);
                    let mut bytes = Vec::new();
                    fs::File::open(path)?
                        .take(4194305)
                        .read_to_end(&mut bytes)?;
                    ensure!(bytes.len() <= 4194304, "PNG 超过 4 MiB");
                    let mut reader = image::ImageReader::with_format(
                        std::io::Cursor::new(&bytes),
                        image::ImageFormat::Png,
                    );
                    let mut limits = image::Limits::default();
                    limits.max_image_width = Some(1024);
                    limits.max_image_height = Some(1024);
                    limits.max_alloc = Some(32 << 20);
                    reader.limits(limits);
                    let mut pixels = reader.decode()?.into_rgba8();
                    for p in pixels.pixels_mut() {
                        let a = p[3] as u16;
                        for v in &mut p.0[..3] {
                            *v = ((*v as u16 * a + 127) / 255) as u8;
                        }
                    }
                    graph.pictures.push(Picture {
                        file,
                        bytes,
                        pixels,
                    });
                    graph.resources.push(id.to_owned());
                }
                "pass" => {
                    let inputs: Vec<_> = tag
                        .attribute("inputs")
                        .context("节点缺少输入")?
                        .split(',')
                        .map(str::trim)
                        .collect();
                    let mut node = json!({"id":id,"inputs":inputs});
                    for field in ["width", "height", "op"] {
                        if let Some(v) = tag.attribute(field) {
                            node[field] = json!(v.parse::<u32>()?);
                        }
                    }
                    if let Some(group) = tag.attribute("group") {
                        node["group"] = json!(group);
                    }
                    for field in ["scale", "amount", "left", "top"] {
                        if let Some(v) = tag.attribute(field) {
                            node[field] = json!(v.parse::<f32>()?);
                        }
                    }
                    for (i, input) in inputs.iter().enumerate() {
                        if let Some(name) = tag.attribute(format!("name{i}").as_str()) {
                            node["bindings"][i.to_string()] = json!({"name":name,"id":input.split_once(':').context("对象提示无效")?.1,"type":tag.attribute(format!("type{i}").as_str()).unwrap_or_default(),"alias":tag.attribute(format!("alias{i}").as_str()).unwrap_or_default()});
                        }
                    }
                    nodes.push(node);
                }
                _ => bail!("未知渲染图元素"),
            }
        }
        graph.defaults = V::Array(nodes);
        graph.plan(&V::Null)?;
        Ok(graph)
    }
    pub fn plan(&self, override_nodes: &V) -> Result<Plan> {
        let flat;
        let override_nodes = if override_nodes.is_object() {
            ensure!(self.editable, "固定图不能使用引用");
            flat = links::compile(override_nodes, &self.resources, &[])?.0;
            &flat
        } else {
            override_nodes
        };
        let defaults = self.defaults.as_array().context("没有渲染图")?;
        let rows = if override_nodes.is_null() {
            defaults
        } else {
            override_nodes.as_array().context("无效节点列表")?
        };
        ensure!(
            (1..=links::MAX).contains(&rows.len())
                && (self.editable || rows.len() == defaults.len()),
            "节点数量无效"
        );
        let mut graph = Plan::default();
        let mut ids = BTreeMap::from([("source", Input::Source)]);
        for (i, id) in self.resources.iter().enumerate() {
            ids.insert(id.as_str(), Input::Picture(i));
        }
        for (i, row) in rows.iter().enumerate() {
            let id = st(row, "id");
            ensure!(
                !id.is_empty()
                    && id.len() <= 48
                    && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    && !ids.contains_key(id),
                "节点名称重复或无效"
            );
            let mut inputs = vec![];
            for input in crate::timeline::arr(row, "inputs") {
                let key = input.as_str().context("输入名称无效")?;
                inputs.push(if key == "@previous" {
                    graph.feedback = true;
                    Input::Previous
                } else if let Some(id) = key
                    .strip_prefix("@object:")
                    .or_else(|| key.strip_prefix("@post:"))
                {
                    ensure!(!id.is_empty() && id.len() <= 256, "对象 ID 无效");
                    Input::Object(ObjectInput {
                        post: key.starts_with("@post:"),
                        id: id.to_owned(),
                    })
                } else {
                    ids.get(key).context("请连接原图、资源或前置节点")?.clone()
                });
            }
            ensure!((1..=4).contains(&inputs.len()), "节点需要 1 到 4 个输入");
            let size = if row.get("width").is_some() || row.get("height").is_some() {
                let dim = |k: &str| {
                    row[k]
                        .as_u64()
                        .filter(|v| (1..=4096).contains(v))
                        .map(|v| v as u32)
                        .context("宽高必须在 1–4096 之间")
                };
                ensure!(row.get("scale").is_none(), "不能同时指定缩放和固定尺寸");
                Some([dim("width")?, dim("height")?])
            } else {
                None
            };
            let number = |k: &str, d: f32| {
                row.get(k).map_or(Ok(d), |v| {
                    v.as_f64().map(|x| x as f32).context("节点参数无效")
                })
            };
            let scale = number("scale", 1.)?;
            let amount = number("amount", 0.5)?;
            let op = number("op", 0.)?;
            ensure!(
                (0.0625..=4.).contains(&scale)
                    && (0.0..=1.).contains(&amount)
                    && (0.0..=5.).contains(&op)
                    && op.fract() == 0.,
                "节点参数越界"
            );
            graph.settings.push(Settings {
                size,
                scale,
                op: op as u32,
                amount,
            });
            graph.nodes.push(inputs);
            ids.insert(id, Input::Node(i));
        }
        let n = graph.nodes.len();
        ensure!(n > 0, "渲染图缺少 pass");
        let mut live = vec![false; n];
        live[n - 1] = true;
        for i in (0..n).rev() {
            ensure!(live[i], "节点未连接到最终输出");
            for input in &graph.nodes[i] {
                if let Input::Node(j) = *input {
                    live[j] = true;
                }
            }
        }
        // An output can be recycled only after its last reader has finished.
        // The final pass writes to the ordinary filter chain.
        let mut last = vec![0; n];
        for (i, inputs) in graph.nodes.iter().enumerate() {
            for input in inputs {
                if let Input::Node(j) = *input {
                    last[j] = i;
                }
            }
        }
        let mut busy = [0; links::MAX - 1];
        for (i, end) in last.into_iter().take(n - 1).enumerate() {
            let slot = busy
                .iter()
                .position(|&until| until <= i)
                .context("分支纹理不足")?;
            busy[slot] = end + 1;
            graph.slots.push(slot);
        }
        Ok(graph)
    }
}

// Expand a deliberately small subset before Naga checks the resulting WGSL.
// No original loop is allowed to survive validation.
pub fn expand(code: &str) -> Result<String> {
    let mut out = String::new();
    let mut lines = code.lines();
    let mut budget = 64usize;
    while let Some(line) = lines.next() {
        let header = line.trim();
        if !(header.starts_with("for ") || header.starts_with("for(")) {
            out.push_str(line);
            out.push('\n');
            continue;
        }
        let compact: String = header.split_ascii_whitespace().collect();
        let rest = compact
            .strip_prefix("for(var")
            .context("循环需要无符号计数器")?;
        let (var, rest) = rest.split_once("=0u;").context("循环必须从 0u 开始")?;
        let var = var.strip_suffix(":u32").unwrap_or(var);
        ensure!(
            !var.is_empty() && var.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
            "无效循环变量"
        );
        let count = rest
            .strip_prefix(&format!("{var}<"))
            .and_then(|s| s.strip_suffix(&format!("u;{var}++){{")))
            .context("需要固定上限和 ++")?
            .parse::<usize>()?;
        ensure!(
            (1..=32).contains(&count) && count <= budget,
            "循环超出展开预算"
        );
        budget -= count;
        let mut body = String::new();
        loop {
            let row = lines.next().context("缺少循环结束行")?;
            if row.trim() == "}" {
                break;
            }
            ensure!(!row.contains(['{', '}']), "展开循环只接受直线代码");
            body.push_str(row);
            body.push('\n');
        }
        ensure!(
            out.len() + count * (body.len() + var.len() + 32) <= 262144,
            "展开代码过大"
        );
        for i in 0..count {
            out.push_str(&format!("{{ let {var} = {i}u;\n{body}}}\n"));
        }
    }
    ensure!(out.len() <= 262144, "展开代码过大");
    Ok(out)
}
