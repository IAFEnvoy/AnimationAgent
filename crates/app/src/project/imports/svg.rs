//! Self-contained static SVG. Retain the validated vector source; only previews are bitmaps.
use super::{Batch, Frame, Item, MAX_FRAMES, MB, size};
use anyhow::{Context, Result, bail, ensure};
use image::RgbaImage;
use resvg::{tiny_skia as sk, usvg};
use roxmltree::{Document, Node, NodeId, ParsingOptions};
use std::collections::HashMap;

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const XLINK_NS: &str = "http://www.w3.org/1999/xlink";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
const MAX_SOURCE: usize = 2 * MB;
const MAX_XML_NODES: u32 = 8192;
const MAX_DEPTH: usize = 48;
const MAX_EXPANDED_NODES: usize = 16_384;
const MAX_EXPANDED_BYTES: usize = 4 * MB;
const MAX_RASTER_PIXELS: usize = 16 * MB;
const MAX_PAINT_PIXELS: u64 = 128 * MB as u64;
const MAX_LAYER_PIXELS: u64 = 32 * MB as u64;

fn fragment(value: &str) -> Result<&str> {
    let id = value
        .strip_prefix('#')
        .context("SVG 只能引用文档内的 #id")?;
    ensure!(
        !id.is_empty()
            && id.len() <= 256
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b)),
        "SVG 片段 ID 无效"
    );
    Ok(id)
}

fn presentation(name: &str) -> bool {
    matches!(
        name,
        "fill"
            | "fill-rule"
            | "fill-opacity"
            | "stroke"
            | "stroke-width"
            | "stroke-dasharray"
            | "stroke-dashoffset"
            | "stroke-linecap"
            | "stroke-linejoin"
            | "stroke-miterlimit"
            | "stroke-opacity"
            | "clip-path"
            | "clip-rule"
            | "color"
            | "stop-color"
            | "stop-opacity"
            | "opacity"
            | "display"
            | "visibility"
            | "paint-order"
            | "shape-rendering"
            | "color-interpolation"
            | "overflow"
            | "transform"
            | "transform-origin"
            | "vector-effect"
    )
}

fn plain_value(value: &str) -> bool {
    value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b.is_ascii_whitespace() || b"#_+.,%()-!".contains(&b))
}

fn paint_ref<'a>(name: &str, value: &'a str, refs: &mut Vec<&'a str>, links: bool) -> Result<()> {
    let value = value.trim();
    if value
        .as_bytes()
        .get(..4)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"url("))
    {
        ensure!(
            links && matches!(name, "fill" | "stroke" | "clip-path"),
            "SVG CSS 不允许该资源引用"
        );
        let (target, fallback) = value[4..].split_once(')').context("SVG url() 缺少右括号")?;
        let target = target.trim();
        let target = target
            .strip_prefix('\'')
            .and_then(|v| v.strip_suffix('\''))
            .or_else(|| target.strip_prefix('"').and_then(|v| v.strip_suffix('"')))
            .unwrap_or(target);
        ensure!(
            plain_value(fallback) && !fallback.contains('('),
            "无效的 SVG 备用颜色"
        );
        refs.push(fragment(target)?);
    } else {
        // No escapes, imports, nested resource functions, comments or protocol strings.
        ensure!(
            plain_value(value)
                && !value
                    .as_bytes()
                    .windows(3)
                    .any(|p| p.eq_ignore_ascii_case(b"url")),
            "无效的 SVG 样式值"
        );
    }
    Ok(())
}

fn declarations<'a>(style: &'a str, refs: &mut Vec<&'a str>, links: bool) -> Result<()> {
    for declaration in style.split(';').map(str::trim).filter(|v| !v.is_empty()) {
        let (name, value) = declaration.split_once(':').context("无效的 SVG CSS 声明")?;
        let name = name.trim();
        ensure!(presentation(name), "SVG 不支持 CSS 属性 {name}");
        paint_ref(name, value, refs, links)?;
    }
    Ok(())
}

fn stylesheet<'a>(style: &'a str, refs: &mut Vec<&'a str>, selectors: &mut usize) -> Result<()> {
    ensure!(style.len() <= 16 * 1024, "SVG 样式表过大");
    let mut rest = style.trim();
    while !rest.is_empty() {
        let (selector, rule) = rest.split_once('{').context("无效的 SVG CSS 选择器")?;
        let (rule, tail) = rule.split_once('}').context("无效的 SVG CSS 规则")?;
        for selector in selector.split(',').map(str::trim) {
            *selectors += 1;
            ensure!(
                *selectors <= 128
                    && !selector.is_empty()
                    && selector.len() <= 128
                    && selector
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_.#*-".contains(&b)),
                "SVG CSS 只支持简单的元素、类和 ID 选择器"
            );
        }
        // Bound selector work and prevent a CSS rule from multiplying a reference across nodes.
        declarations(rule, refs, false)?;
        rest = tail.trim();
    }
    Ok(())
}

struct Graph<'a> {
    ids: HashMap<&'a str, Node<'a, 'a>>,
    refs: HashMap<NodeId, Vec<&'a str>>,
    weight: HashMap<NodeId, usize>,
    seen: HashMap<NodeId, Option<Cost>>,
}

#[derive(Clone, Copy, Default)]
struct Cost {
    nodes: usize,
    bytes: usize,
    depth: usize,
}

impl<'a> Graph<'a> {
    fn visit(&mut self, node: Node<'a, 'a>, depth: usize) -> Result<Cost> {
        ensure!(depth <= MAX_DEPTH, "SVG 结构或引用嵌套过深");
        if let Some(result) = self.seen.get(&node.id()) {
            let result = result.context("SVG 含循环引用")?;
            ensure!(
                depth + result.depth - 1 <= MAX_DEPTH,
                "SVG 结构或引用嵌套过深"
            );
            return Ok(result);
        }
        self.seen.insert(node.id(), None);
        let references = self
            .refs
            .get(&node.id())
            .into_iter()
            .flatten()
            .map(|id| {
                self.ids
                    .get(id)
                    .copied()
                    .with_context(|| format!("SVG 引用了不存在的 #{id}"))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut cost = Cost {
            nodes: 1,
            bytes: self.weight[&node.id()],
            depth: 1,
        };
        for child in node.children().filter(Node::is_element).chain(references) {
            let child = self.visit(child, depth + 1)?;
            cost.nodes += child.nodes;
            cost.bytes += child.bytes;
            cost.depth = cost.depth.max(child.depth + 1);
            ensure!(
                cost.nodes <= MAX_EXPANDED_NODES && cost.bytes <= MAX_EXPANDED_BYTES,
                "SVG 引用展开后过大"
            );
        }
        self.seen.insert(node.id(), Some(cost));
        Ok(cost)
    }
}

fn validate<'a>(doc: &'a Document<'a>) -> Result<()> {
    let root = doc.root_element();
    ensure!(
        root.tag_name().name() == "svg"
            && matches!(root.tag_name().namespace(), None | Some(SVG_NS)),
        "根元素不是 SVG"
    );
    let mut graph = Graph {
        ids: HashMap::new(),
        refs: HashMap::new(),
        weight: HashMap::new(),
        seen: HashMap::new(),
    };
    let mut selectors = 0;
    for node in doc.descendants() {
        ensure!(!node.is_pi(), "SVG 不允许 XML 处理指令或外部样式表");
        if !node.is_element() {
            continue;
        }
        let tag = node.tag_name().name();
        ensure!(
            matches!(node.tag_name().namespace(), None | Some(SVG_NS)),
            "SVG 不允许外部命名空间元素"
        );
        ensure!(
            matches!(
                tag,
                "svg"
                    | "g"
                    | "defs"
                    | "symbol"
                    | "use"
                    | "path"
                    | "rect"
                    | "circle"
                    | "ellipse"
                    | "line"
                    | "polyline"
                    | "polygon"
                    | "linearGradient"
                    | "radialGradient"
                    | "stop"
                    | "clipPath"
                    | "title"
                    | "desc"
                    | "style"
            ),
            "SVG 不支持元素 <{tag}>；文字请先转曲，位图/滤镜等请移除"
        );
        let refs = graph.refs.entry(node.id()).or_default();
        let mut weight = 0;
        for attr in node.attributes() {
            let (name, value) = (attr.name(), attr.value());
            weight += value.len();
            match (attr.namespace(), name) {
                (None, "href") | (Some(XLINK_NS), "href") => {
                    ensure!(
                        matches!(tag, "use" | "linearGradient" | "radialGradient"),
                        "SVG 元素 <{tag}> 不允许 href"
                    );
                    refs.push(fragment(value.trim())?);
                }
                (Some(XML_NS), "space" | "lang") => (),
                (None, "id") => {
                    ensure!(
                        !value.is_empty() && graph.ids.insert(value, node).is_none(),
                        "SVG 含空白或重复 ID"
                    );
                }
                (None, "style") => declarations(value, refs, true)?,
                (None, name) if presentation(name) => paint_ref(name, value, refs, true)?,
                (
                    None,
                    "class"
                    | "role"
                    | "version"
                    | "type"
                    | "x"
                    | "y"
                    | "width"
                    | "height"
                    | "viewBox"
                    | "preserveAspectRatio"
                    | "d"
                    | "points"
                    | "rx"
                    | "ry"
                    | "cx"
                    | "cy"
                    | "r"
                    | "x1"
                    | "x2"
                    | "y1"
                    | "y2"
                    | "fx"
                    | "fy"
                    | "fr"
                    | "gradientUnits"
                    | "gradientTransform"
                    | "spreadMethod"
                    | "offset"
                    | "clipPathUnits"
                    | "pathLength",
                ) => (),
                (None, name) if name.starts_with("aria-") || name.starts_with("data-") => (),
                _ => bail!("SVG 不支持属性 {name}"),
            }
        }
        if tag == "style" {
            let mut blocks = node.children().filter(Node::is_text);
            if let Some(text) = blocks.next().and_then(|n| n.text()) {
                // Do not allow markup to split CSS tokens in the source.
                ensure!(
                    node.children().count() == 1,
                    "SVG 样式表只接受纯文本或 CDATA"
                );
                weight += text.len();
                stylesheet(text, refs, &mut selectors)?;
            }
        }
        graph.weight.insert(node.id(), weight);
    }
    graph.visit(root, 1)?;
    Ok(())
}

fn parse(data: &[u8]) -> Result<usvg::Tree> {
    ensure!(data.len() <= MAX_SOURCE, "SVG 源文件超过 2 MiB");
    let text = std::str::from_utf8(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data))
        .context("SVG 必须是 UTF-8")?;
    let doc = Document::parse_with_options(
        text,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: MAX_XML_NODES,
            ..Default::default()
        },
    )
    .context("无效的 SVG XML（不允许 DTD）")?;
    validate(&doc)?;
    let options = usvg::Options {
        resources_dir: None,
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_xmltree(&doc, &options).context("SVG 矢量内容或画布无效")?;
    intrinsic(&tree)?;
    Ok(tree)
}

pub(super) fn dimensions(data: &[u8]) -> Result<[u32; 2]> {
    intrinsic(&parse(data)?)
}
pub(crate) fn load_scaled(path: &std::path::Path, edge: u32) -> Result<RgbaImage> {
    use std::io::Read;
    let mut data = Vec::new();
    std::fs::File::open(path)?
        .take((MAX_SOURCE + 1) as u64)
        .read_to_end(&mut data)?;
    let tree = parse(&data)?;
    let [w, h] = intrinsic(&tree)?;
    let scale = edge.clamp(1, 4096) as f32 / w.max(h) as f32;
    raster(
        &tree,
        (w as f32 * scale).round().max(1.) as u32,
        (h as f32 * scale).round().max(1.) as u32,
    )
}
fn intrinsic(tree: &usvg::Tree) -> Result<[u32; 2]> {
    let s = tree.size();
    let dims = [s.width().ceil() as u32, s.height().ceil() as u32];
    size(dims[0], dims[1])?;
    Ok(dims)
}

// Clip paths can apply other clips and allocate an additional layer for each one.
// The XML reference graph has already bounded this walk's total nodes and depth.
fn clip_cost(clip: &usvg::ClipPath) -> (u64, u64) {
    let mut layers = 0;
    let mut paths = 0;
    let mut clips = vec![clip];
    while let Some(clip) = clips.pop() {
        layers += 2; // clip pixmap and alpha mask (rounded up to pixmap size)
        clips.extend(clip.clip_path());
        let mut groups = vec![clip.root()];
        while let Some(group) = groups.pop() {
            for node in group.children() {
                if let usvg::Node::Group(child) = node {
                    if let Some(nested) = child.clip_path() {
                        layers += 1;
                        clips.push(nested);
                    }
                    groups.push(child);
                } else {
                    paths += 1;
                }
            }
        }
    }
    (layers, paths)
}

fn raster(tree: &usvg::Tree, width: u32, height: u32) -> Result<RgbaImage> {
    let pixels = size(width, height)?;
    ensure!(pixels <= MAX_RASTER_PIXELS, "SVG 栅格化目标超过 16 M 像素");
    let sx = width as f32 / tree.size().width();
    let sy = height as f32 / tree.size().height();
    ensure!(sx.is_finite() && sy.is_finite(), "SVG 缩放比例无效");

    // resvg can allocate an offscreen layer for clips and group opacity, potentially larger
    // than the viewport. Budget the painted area plus total offscreen area before rendering.
    let area = |w: f32, h: f32, factor: u32| -> u64 {
        let dim = |n: f32, scale: f32, bound: u32| -> u64 {
            ((n * scale).ceil() + 4.).min((bound * factor) as f32) as u64
        };
        dim(w, sx, width) * dim(h, sy, height)
    };
    let mut paint = 0;
    let mut layers = 0;
    let mut pending = vec![tree.root()];
    while let Some(group) = pending.pop() {
        if group.should_isolate() {
            let b = group.abs_layer_bounding_box();
            let a = area(b.width(), b.height(), 5);
            layers += a;
            paint += a;
            if let Some(clip) = group.clip_path() {
                let (clip_layers, clip_paths) = clip_cost(clip);
                layers += a * clip_layers;
                paint += a * clip_paths;
            }
            ensure!(layers <= MAX_LAYER_PIXELS, "SVG 中间图层栅格化预算超限");
            ensure!(paint <= MAX_PAINT_PIXELS, "SVG 绘制预算超限");
        }
        for node in group.children() {
            if let usvg::Node::Group(child) = node {
                pending.push(child);
            } else {
                let b = node.abs_stroke_bounding_box();
                paint += area(b.width(), b.height(), 5);
                ensure!(paint <= MAX_PAINT_PIXELS, "SVG 绘制预算超限");
            }
        }
    }
    let mut pixmap = sk::Pixmap::new(width, height).context("无法分配 SVG 位图")?;
    resvg::render(
        tree,
        sk::Transform::from_scale(sx, sy),
        &mut pixmap.as_mut(),
    );
    RgbaImage::from_raw(width, height, pixmap.take_demultiplied()).context("SVG 位图尺寸错误")
}

/// Rasterize a validated/self-contained SVG to an exact RGBA size (straight alpha).
/// Choose width/height with the asset's aspect ratio to avoid stretching.
#[cfg(test)]
pub(crate) fn rasterize(data: &[u8], width: u32, height: u32) -> Result<RgbaImage> {
    size(width, height)?;
    ensure!(
        width as usize * height as usize <= MAX_RASTER_PIXELS,
        "SVG 栅格化目标超过 16 M 像素"
    );
    raster(&parse(data)?, width, height)
}

impl Batch {
    /// Catalog the original scalable SVG, not the 96-pixel preview.
    pub(super) fn svg(&mut self, name: String, data: &[u8]) -> Result<()> {
        ensure!(self.count < MAX_FRAMES, "批次帧数超过 4096");
        let tree = parse(data)?;
        let [w, h] = intrinsic(&tree)?;
        let pixels = size(w, h)?;
        ensure!(
            self.pixels + pixels <= 256 * MB && self.bytes + data.len() <= 384 * MB,
            "素材批次过大，请分批导入"
        );
        let s = tree.size();
        let scale = (96. / s.width().max(s.height())).min(1.);
        let thumb = raster(
            &tree,
            (s.width() * scale).round().max(1.) as u32,
            (s.height() * scale).round().max(1.) as u32,
        )?;
        let image = self.picture(w, h, data.to_vec(), "svg")?;
        self.count += 1;
        self.items.push(Item {
            name,
            thumb,
            frames: vec![Frame { image, ms: 100. }],
            checked: true,
            layer: None,
            origin: "SVG".into(),
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn retains_vector_source_and_preserves_straight_alpha_at_multiple_scales() -> Result<()> {
        let data = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100">
            <style>.art { fill: red; fill-opacity:.5 }</style>
            <path class="art" d="M0 0H100V100H0Z"/>
        </svg>"#;
        let mut batch = Batch::default();
        batch.svg("矢量".into(), data)?;
        assert_eq!(batch.count, 1);
        assert_eq!(batch.bytes, data.len());
        assert_eq!(batch.pixels, 20_000);
        let item = &batch.items[0];
        assert_eq!(item.first().size, [200, 100]);
        assert_eq!(dimensions(data)?, [200, 100]);
        assert_eq!(item.first().ext, "svg");
        assert_eq!(item.first().bytes, data);
        assert_eq!(item.thumb.dimensions(), (96, 48));
        for scale in [1, 3] {
            let output = rasterize(data, 200 * scale, 100 * scale)?;
            assert_eq!(output.dimensions(), (200 * scale, 100 * scale));
            assert_eq!(output[(25 * scale, 25 * scale)], Rgba([255, 0, 0, 128]));
            assert_eq!(output[(150 * scale, 25 * scale)], Rgba([0; 4]));
        }
        Ok(())
    }

    #[test]
    fn supports_local_xlink_gradient_and_clip_references() -> Result<()> {
        let data = br##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="4" height="4">
            <defs>
              <linearGradient id="paint"><stop stop-color="#0f0"/></linearGradient>
              <rect id="tile" width="2" height="2" fill="url(#paint)"/>
              <clipPath id="mask"><rect x="1" y="1" width="1" height="1"/></clipPath>
            </defs>
            <g clip-path="url(#mask)"><use xlink:href="#tile" x="1" y="1"/></g>
        </svg>"##;
        let output = rasterize(data, 40, 40)?;
        assert_eq!(output[(15, 15)], Rgba([0, 255, 0, 255]));
        assert_eq!(output[(25, 15)], Rgba([0; 4]));
        Ok(())
    }

    #[test]
    fn rejects_active_or_external_content() {
        for data in [
            r#"<!DOCTYPE svg SYSTEM "http://example.test/remote.dtd"><svg width="2" height="2"/>"#,
            r#"<?xml-stylesheet href="external.css"?><svg width="2" height="2"/>"#,
            r#"<svg width="2" height="2"><use href="../other.svg#id"/></svg>"#,
            r#"<svg width="2" height="2"><image href="data:image/png;base64,AAAA"/></svg>"#,
            r##"<svg width="2" height="2" xml:base="https://example.test/"><use href="#id"/></svg>"##,
            r#"<svg width="2" height="2" onload="alert(1)"><rect width="2" height="2"/></svg>"#,
            r#"<svg width="2" height="2"><script>bad()</script></svg>"#,
            r#"<svg width="2" height="2"><style>@import 'external.css';</style></svg>"#,
            r#"<svg width="2" height="2"><rect fill="url(https://example.test/paint.svg#a)"/></svg>"#,
            r#"<svg width="2" height="2"><style>rect{fill:u\72l(https://example.test/x)}</style></svg>"#,
        ] {
            assert!(rasterize(data.as_bytes(), 2, 2).is_err(), "accepted {data}");
        }
    }

    #[test]
    fn rejects_over_budget_raster_work_before_allocating_layers() {
        let data = br##"<svg width="10" height="10"><defs>
            <clipPath id="a"><rect width="9" height="9"/></clipPath>
            <clipPath clip-path="url(#a)" id="b"><rect width="9" height="9"/></clipPath>
            </defs><g clip-path="url(#b)"><rect width="10" height="10"/></g></svg>"##;
        assert!(rasterize(data, 64, 64).is_ok());
        assert!(
            rasterize(data, 4096, 4096)
                .unwrap_err()
                .to_string()
                .contains("中间图层")
        );
    }

    #[test]
    fn enforces_source_canvas_raster_and_expansion_limits() -> Result<()> {
        let mut batch = Batch::default();
        let data = br#"<svg width="2" height="2"><rect width="1" height="1"/></svg>"#;
        assert!(rasterize(data, 16_384, 1025).is_err());
        assert!(
            batch
                .svg("large".into(), &vec![b' '; MAX_SOURCE + 1])
                .is_err()
        );
        assert!(
            batch
                .svg(
                    "large canvas".into(),
                    br#"<svg width="100000000" height="1"/>"#
                )
                .is_err()
        );
        let cycle = br##"<svg width="2" height="2"><g id="loop"><use href="#loop"/></g></svg>"##;
        assert!(
            batch
                .svg("cycle".into(), cycle)
                .unwrap_err()
                .to_string()
                .contains("循环")
        );
        let mut expansion =
            String::from(r#"<svg width="2" height="2"><defs><rect id="a0" width="1" height="1"/>"#);
        for i in 1..24 {
            let prior = i - 1;
            expansion.push_str(&format!(
                r##"<g id="a{i}"><use href="#a{prior}"/><use href="#a{prior}"/></g>"##
            ));
        }
        expansion.push_str(r##"</defs><use href="#a23"/></svg>"##);
        assert!(
            batch
                .svg("expansion".into(), expansion.as_bytes())
                .unwrap_err()
                .to_string()
                .contains("展开")
        );
        assert_eq!(
            (batch.count, batch.bytes, batch.pixels, batch.items.len()),
            (0, 0, 0, 0)
        );
        Ok(())
    }
}
