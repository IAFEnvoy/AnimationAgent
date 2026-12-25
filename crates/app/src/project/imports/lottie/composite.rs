//! Rasterize each mixed precomp on its local clock and canvas. Native vector
//! runs and mask carriers share the image-free rasterlottie build; only decoded
//! images cross stack boundaries, never paths or duplicate encoded buffers.
use super::*;
use rasterlottie::{AnimatedValue, Layer, LayerType, PositionValue, PreparedAnimation};
use tiny_skia as sk;

mod effects;
type Images = HashMap<String, sk::Pixmap>;

pub(super) struct Plan<'a> {
    pub(super) notices: std::collections::BTreeSet<String>,
    root: Stack<'a>,
    images: Images,
}

struct Stack<'a> {
    width: u32,
    height: u32,
    layers: &'a [Layer],
    passes: Vec<Pass<'a>>,
}

struct Pass<'a> {
    content: Content<'a>,
    matte: Option<(u8, Box<Pass<'a>>)>,
}

enum Content<'a> {
    Vector(Box<PreparedAnimation>),
    Bitmap {
        effects: Vec<effects::Effect>,
        index: usize,
        as_matte: bool,
        child: Option<Stack<'a>>,
        mask: Option<Box<PreparedAnimation>>,
    },
}

fn component(value: &V, axis: usize) -> Option<f32> {
    value
        .as_f64()
        .or_else(|| value.get(axis)?.as_f64())
        .map(|v| v as f32)
}
fn sample(prop: Option<&AnimatedValue>, axis: usize, t: f32, default: f32) -> f32 {
    let Some(k) = prop.and_then(|p| p.keyframes.as_ref()) else {
        return default;
    };
    if let Some(n) = component(k, axis) {
        return n;
    }
    let Some(keys) = k.as_array().filter(|a| !a.is_empty()) else {
        return default;
    };
    let i = keys
        .partition_point(|v| crate::timeline::n(v, "t", 0.) <= t)
        .saturating_sub(1);
    let a = &keys[i];
    let start = component(&a["s"], axis)
        .or_else(|| {
            i.checked_sub(1)
                .and_then(|j| component(&keys[j]["e"], axis))
        })
        .unwrap_or(default);
    let Some(b) = keys.get(i + 1) else {
        return start;
    };
    if a["h"] == 1 {
        return start;
    }
    let end = component(&b["s"], axis)
        .or_else(|| component(&a["e"], axis))
        .unwrap_or(start);
    let time = crate::timeline::n(a, "t", 0.);
    let mut u = ((t - time) / (crate::timeline::n(b, "t", time) - time).max(1e-6)).clamp(0., 1.);
    if a["o"].is_object() && a["i"].is_object() {
        let curve = |key: &str, x: f32| {
            let c = |v: &V, d| component(v, axis).or_else(|| component(v, 0)).unwrap_or(d);
            let y = 1. - x;
            3. * y * y * x * c(&a["o"][key], 0.) + 3. * y * x * x * c(&a["i"][key], 1.) + x * x * x
        };
        let (mut lo, mut hi) = (0., 1.);
        for _ in 0..16 {
            let mid = (lo + hi) * 0.5;
            if curve("x", mid) < u {
                lo = mid
            } else {
                hi = mid
            }
        }
        u = curve("y", (lo + hi) * 0.5);
    }
    start + (end - start) * u
}
fn transform(layer: &Layer, t: f32) -> (sk::Transform, f32) {
    let Some(k) = &layer.transform else {
        return (sk::Transform::identity(), 1.);
    };
    let pos = |axis| match &k.position {
        Some(PositionValue::Combined(p)) => sample(Some(p), axis, t, 0.),
        Some(PositionValue::Split(p)) => sample(
            if axis == 0 {
                p.x.as_ref()
            } else {
                p.y.as_ref()
            },
            0,
            t,
            0.,
        ),
        _ => 0.,
    };
    let scale = |axis| sample(k.scale.as_ref(), axis, t, 100.) / 100.;
    let anchor = |axis| sample(k.anchor.as_ref(), axis, t, 0.);
    let m = sk::Transform::from_translate(pos(0), pos(1))
        .pre_rotate(sample(k.rotation.as_ref(), 0, t, 0.))
        .pre_scale(scale(0), scale(1))
        .pre_translate(-anchor(0), -anchor(1));
    (
        m,
        (sample(k.opacity.as_ref(), 0, t, 100.) / 100.).clamp(0., 1.),
    )
}
impl<'a> Plan<'a> {
    pub(super) fn new(anim: &'a Animation, source: &mut Source<'_>, raw: &V) -> Result<Self> {
        let mut images = HashMap::new();
        let mut pixels = 0;
        let mut bytes = 0;
        let mut assets = HashMap::new();
        for (index, asset) in anim.assets.iter().enumerate() {
            ensure!(
                assets.insert(asset.id.as_str(), index).is_none(),
                "Lottie 资源 ID 重复"
            );
            if !asset.is_image_asset() {
                continue;
            }
            let data = source
                .image(asset)
                .with_context(|| format!("读取 Lottie 图片 {} 失败", asset.id))?;
            bytes += data.len();
            ensure!(bytes <= 64 * MB, "Lottie 图片总量超限");
            let (w, h) = bitmap::dimensions(&data)?;
            pixels += size(w, h)?;
            ensure!(pixels <= 32 * MB, "Lottie 图片像素总量超限");
            let mut img = image::load_from_memory(&data)?.into_rgba8();
            for px in img.pixels_mut() {
                let alpha = u16::from(px[3]);
                for c in &mut px.0[..3] {
                    *c = ((u16::from(*c) * alpha + 127) / 255) as u8;
                }
            }
            let pm = sk::Pixmap::from_vec(
                img.into_raw(),
                sk::IntSize::from_wh(w, h).context("无效图片尺寸")?,
            )
            .context("无效图片数据")?;
            ensure!(
                images.insert(asset.id.clone(), pm).is_none(),
                "图片 ID 重复"
            );
        }
        // Plain vector-only compositions can stay on the native path.
        if images.is_empty()
            && !anim
                .layers
                .iter()
                .chain(anim.assets.iter().flat_map(|a| &a.layers))
                .any(|l| {
                    l.track_matte.unwrap_or(0) != 0
                        || (l.layer_type == LayerType::PRECOMP
                            && l.effects.iter().any(|e| e["en"] != 0 && e["en"] != false))
                })
        {
            validate_tree(anim, &anim.layers, &assets, 0, &mut 0)?;
            let prepared = Renderer::default()
                .prepare(anim)
                .context("Lottie 含不支持的功能或资源")?;
            return Ok(Self {
                notices: Default::default(),
                images,
                root: Stack {
                    width: anim.width,
                    height: anim.height,
                    layers: &anim.layers,
                    passes: vec![Pass {
                        content: Content::Vector(Box::new(prepared)),
                        matte: None,
                    }],
                },
            });
        }
        let mut builder = Builder {
            anim,
            raw,
            assets,
            images: &images,
            passes: 0,
            work: 0,
            vector_bytes: 0,
            notices: Default::default(),
        };
        let root = builder.stack(&anim.layers, &raw["layers"], (anim.width, anim.height), 0)?;
        Ok(Self {
            root,
            notices: builder.notices,
            images,
        })
    }

    pub(super) fn frame(&self, anim: &Animation, t: f32) -> Result<RgbaImage> {
        let mut dst = self.root.render(&self.images, t, anim.frame_rate)?;
        // Both renderers use premultiplied pixels. Convert only once, after the
        // outermost stack, including mattes and precomposition opacity.
        for px in dst.data_mut().chunks_exact_mut(4) {
            let a = u16::from(px[3]);
            if a > 0 && a < 255 {
                for c in &mut px[..3] {
                    *c = ((u16::from(*c) * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        RgbaImage::from_raw(anim.width, anim.height, dst.take()).context("Lottie 帧尺寸错误")
    }
}

fn validate_tree(
    anim: &Animation,
    layers: &[Layer],
    assets: &HashMap<&str, usize>,
    depth: usize,
    total: &mut usize,
) -> Result<()> {
    ensure!(depth <= 16, "预合成循环或嵌套过深");
    *total += layers.len();
    ensure!(*total <= 65536, "预合成展开图层过多");
    for l in layers {
        if l.layer_type == LayerType::PRECOMP {
            let i = l
                .ref_id
                .as_deref()
                .and_then(|id| assets.get(id))
                .context("Lottie 预合成引用缺失")?;
            validate_tree(anim, &anim.assets[*i].layers, assets, depth + 1, total)?;
        }
    }
    Ok(())
}

struct Builder<'a, 'b> {
    anim: &'a Animation,
    raw: &'b V,
    assets: HashMap<&'a str, usize>,
    images: &'b Images,
    passes: usize,
    work: usize,
    vector_bytes: usize,
    notices: std::collections::BTreeSet<String>,
}

fn rectangle(
    w: u32,
    h: u32,
    pad: u32,
    [r, g, b]: [f32; 3],
) -> Result<Vec<rasterlottie::ShapeItem>> {
    Ok(serde_json::from_value(json!([{"ty":"gr","it":[
        {"ty":"rc","p":{"a":0,"k":[w as f32/2.,h as f32/2.]},"s":{"a":0,"k":[w+pad,h+pad]},"r":{"a":0,"k":0}},
        {"ty":"fl","c":{"a":0,"k":[r,g,b,1]},"o":{"a":0,"k":100}},
        {"ty":"tr","p":{"a":0,"k":[0,0]},"s":{"a":0,"k":[100,100]}}
    ]}]))?)
}

fn matte_index(layer: &Layer, i: usize, indices: &HashMap<i64, usize>) -> Result<Option<usize>> {
    if layer.track_matte.unwrap_or(0) == 0 {
        return Ok(None);
    }
    ensure!(layer.track_matte_mode().is_some(), "不支持的轨道遮罩模式");
    let source = match layer.matte_parent {
        Some(id) => indices.get(&id).copied(),
        None => i.checked_sub(1),
    }
    .context("轨道遮罩来源缺失")?;
    ensure!(source != i, "轨道遮罩不能引用自身");
    Ok(Some(source))
}

impl<'a> Builder<'a, '_> {
    fn stack(
        &mut self,
        layers: &'a [Layer],
        raw: &V,
        dims: (u32, u32),
        depth: usize,
    ) -> Result<Stack<'a>> {
        ensure!(depth <= 16, "预合成循环或嵌套过深");
        let (width, height) = dims;
        let area = size(width, height)?;
        self.work += area;
        ensure!(self.work <= 64 * MB, "预合成画布总量超限");
        let mut stack = Stack {
            width,
            height,
            layers,
            passes: Vec::new(),
        };
        ensure!(layers.len() <= 4096, "单个合成图层过多");
        let mut indices = HashMap::new();
        for (i, layer) in layers.iter().enumerate() {
            if let Some(id) = layer.index {
                ensure!(indices.insert(id, i).is_none(), "Lottie 图层编号重复");
            }
        }
        for layer in layers {
            let mut parent = layer.parent;
            for _ in 0..64 {
                let Some(id) = parent else { break };
                parent = layers[*indices.get(&id).context("图层父级缺失")?].parent;
            }
            ensure!(parent.is_none(), "图层父级循环或嵌套过深");
        }
        let sources = layers
            .iter()
            .enumerate()
            .map(|(i, l)| matte_index(l, i, &indices))
            .collect::<Result<Vec<_>>>()?;
        let mut consumed = vec![false; layers.len()];
        for i in 0..layers.len() {
            // Validate even components with no visible sink (all sources consumed).
            let mut current = i;
            let mut links = 0;
            while let Some(j) = sources[current] {
                links += 1;
                ensure!(j != i && links <= 16, "轨道遮罩循环或超过 16 级");
                consumed[j] = true;
                current = j;
            }
        }
        let standalone = |i: usize| {
            let l = &layers[i];
            consumed[i]
                || l.is_matte_source_layer()
                || l.track_matte.unwrap_or(0) != 0
                || matches!(l.layer_type, LayerType::IMAGE | LayerType::PRECOMP)
        };
        let mut end = layers.len();
        while end > 0 {
            let i = end - 1;
            if consumed[i] || layers[i].is_matte_source_layer() {
                end = i;
                continue;
            }
            let mut begin = i;
            if !standalone(i) {
                while begin > 0 && !standalone(begin - 1) {
                    begin -= 1;
                }
            }
            let mut pass = self.pass(&stack, raw, begin..end, depth, false)?;
            let mut tail = &mut pass;
            let mut current = i;
            while let Some(j) = sources[current] {
                self.work += 2 * area;
                ensure!(self.work <= 64 * MB, "遮罩临时画布超限");
                let source = self.pass(&stack, raw, j..j + 1, depth, true)?;
                tail = &mut tail
                    .matte
                    .insert((layers[current].track_matte.unwrap(), Box::new(source)))
                    .1;
                current = j;
            }
            stack.passes.push(pass);
            end = begin;
        }
        Ok(stack)
    }

    fn pass(
        &mut self,
        stack: &Stack<'a>,
        raw: &V,
        range: std::ops::Range<usize>,
        depth: usize,
        as_matte: bool,
    ) -> Result<Pass<'a>> {
        self.passes += 1;
        ensure!(self.passes <= 128, "Lottie 合成层过多");
        let index = range.start;
        let layer = &stack.layers[index];
        let content = if matches!(layer.layer_type, LayerType::IMAGE | LayerType::PRECOMP) {
            let effects = effects::parse(&layer.effects, &mut self.notices)?;
            let id = layer.ref_id.as_deref().context("缺少图层资源引用")?;
            let (child, w, h) = if layer.layer_type == LayerType::IMAGE {
                let image = self.images.get(id).context("Lottie 图片引用缺失")?;
                (None, image.width(), image.height())
            } else {
                let asset_index = *self.assets.get(id).context("Lottie 预合成引用缺失")?;
                let asset = &self.anim.assets[asset_index];
                ensure!(
                    !asset.is_image_asset() && layer.stretch.is_finite() && layer.stretch != 0.,
                    "预合成引用或时间伸缩无效"
                );
                let dim = |key: &str, fallback: u32| -> Result<u32> {
                    match raw[index].get(key) {
                        None => Ok(fallback),
                        Some(v) => u32::try_from(v.as_u64().context("预合成尺寸无效")?)
                            .context("预合成尺寸超限"),
                    }
                };
                let w = dim("w", asset.width.unwrap_or(stack.width))?;
                let h = dim("h", asset.height.unwrap_or(stack.height))?;
                let document = self.raw;
                let child = self.stack(
                    &asset.layers,
                    &document["assets"][asset_index]["layers"],
                    (w, h),
                    depth + 1,
                )?;
                (Some(child), w, h)
            };
            let local_effects = child.is_some() && !effects.is_empty();
            let (effect_w, effect_h) = if local_effects {
                (w, h)
            } else {
                (stack.width, stack.height)
            };
            self.work += effects.len() * size(effect_w, effect_h)?;
            ensure!(self.work <= 64 * MB, "图片或预合成特效画布超限");
            if local_effects {
                self.notices.insert("Lottie：预合成特效使用局部像素坐标，在图层变换和不透明度之前烘入；超出预合成边界的特效像素裁切。".into());
            }
            let mask = if layer
                .masks
                .iter()
                .all(|m| m.mask_mode() == Some(rasterlottie::MaskMode::None))
            {
                None
            } else {
                self.work += 5 * size(effect_w, effect_h)?;
                ensure!(self.work <= 64 * MB, "蒙版临时画布超限");
                Some(self.vector(stack, raw, range, Some((w, h)), as_matte, local_effects)?)
            };
            Content::Bitmap {
                effects,
                index,
                child,
                mask,
                as_matte,
            }
        } else {
            Content::Vector(self.vector(stack, raw, range, None, as_matte, false)?)
        };
        Ok(Pass {
            content,
            matte: None,
        })
    }

    fn vector(
        &mut self,
        stack: &Stack<'a>,
        raw: &V,
        range: std::ops::Range<usize>,
        mask: Option<(u32, u32)>,
        as_matte: bool,
        local_mask: bool,
    ) -> Result<Box<PreparedAnimation>> {
        // Keep only this run and its transform ancestors. Never clone encoded
        // image assets or unrelated precomps into each prepared animation.
        let mut layers = Vec::new();
        let mut included = std::collections::HashSet::new();
        for i in range.clone() {
            let mut next = Some(i);
            let mut depth = 0;
            while let Some(j) = next {
                if !included.insert(j) {
                    break;
                }
                depth += 1;
                ensure!(depth <= 64, "父级嵌套过深");
                self.vector_bytes += serde_json::to_vec(&raw[j])?.len();
                ensure!(self.vector_bytes <= 16 * MB, "矢量合成数据超限");
                next = stack.layers[j]
                    .parent
                    .filter(|_| !local_mask)
                    .map(|id| {
                        stack
                            .layers
                            .iter()
                            .position(|l| l.index == Some(id))
                            .context("图层父级缺失")
                    })
                    .transpose()?;
            }
        }
        for (i, l) in stack.layers.iter().enumerate() {
            if !included.contains(&i) {
                continue;
            }
            let mut l = l.clone();
            l.matte_source = None;
            l.matte_parent = None;
            l.track_matte = None;
            if !range.contains(&i) {
                l.layer_type = LayerType::NULL;
                l.shapes.clear();
                l.text = None;
                l.effects.clear();
                l.masks.clear();
            } else {
                if as_matte {
                    l.hidden = false;
                }
                if l.layer_type == LayerType::SOLID {
                    let solid = &raw[i];
                    let w = solid["sw"].as_u64().context("纯色图层宽度缺失")?;
                    let h = solid["sh"].as_u64().context("纯色图层高度缺失")?;
                    ensure!(
                        (1..=16384).contains(&w) && (1..=16384).contains(&h),
                        "纯色图层尺寸超限"
                    );
                    let hex = st(solid, "sc").trim_start_matches('#');
                    ensure!(
                        hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()),
                        "纯色图层颜色无效"
                    );
                    let rgb = u32::from_str_radix(hex, 16)?;
                    let channel = |shift: u32| ((rgb >> shift) & 255) as f32 / 255.;
                    l.layer_type = LayerType::SHAPE;
                    l.shapes =
                        rectangle(w as u32, h as u32, 0, [channel(16), channel(8), channel(0)])?;
                }
                if let Some((w, h)) = mask {
                    l.effects.clear();
                    // Use the native animated Bezier/mask implementation on an
                    // opaque carrier. Pad its edges to avoid double filtering.
                    l.layer_type = LayerType::SHAPE;
                    if local_mask {
                        l.parent = None;
                        l.transform = None;
                    } else if let Some(k) = &mut l.transform {
                        k.opacity = None;
                    }
                    l.masks
                        .retain(|m| m.mask_mode() != Some(rasterlottie::MaskMode::None));
                    l.shapes = rectangle(w, h, 4, [1.; 3])?;
                }
            }
            l.ref_id = None;
            l.time_remap = None;
            layers.push(l);
        }
        let (width, height) = mask
            .filter(|_| local_mask)
            .unwrap_or((stack.width, stack.height));
        let part = Animation {
            width,
            height,
            layers,
            assets: vec![],
            in_point: -f32::MAX,
            out_point: f32::MAX,
            frame_rate: self.anim.frame_rate,
            version: String::new(),
            fonts: Default::default(),
            chars: vec![],
        };
        Ok(Box::new(
            Renderer::default()
                .prepare(&part)
                .context("Lottie 含不支持的功能或资源")?,
        ))
    }
}

impl Stack<'_> {
    fn canvas(&self) -> Result<sk::Pixmap> {
        sk::Pixmap::new(self.width, self.height).context("Lottie 画布尺寸错误")
    }
    fn render(&self, images: &Images, t: f32, fps: f32) -> Result<sk::Pixmap> {
        ensure!(t.is_finite(), "预合成时间无效");
        if let [
            Pass {
                content: Content::Vector(prepared),
                matte: None,
            },
        ] = self.passes.as_slice()
        {
            let out = prepared.render_frame(t, RenderConfig::default())?;
            return sk::Pixmap::from_vec(
                out.pixels,
                sk::IntSize::from_wh(self.width, self.height).context("无效画布尺寸")?,
            )
            .context("帧尺寸错误");
        }
        let mut dst = self.canvas()?;
        for pass in &self.passes {
            self.draw_pass(pass, images, t, fps, &mut dst)?;
        }
        Ok(dst)
    }
    fn draw_pass(
        &self,
        pass: &Pass<'_>,
        images: &Images,
        t: f32,
        fps: f32,
        dst: &mut sk::Pixmap,
    ) -> Result<()> {
        if let Some((mode, source)) = &pass.matte {
            let mut target = self.canvas()?;
            self.draw(&pass.content, images, t, fps, &mut target)?;
            let mut matte = self.canvas()?;
            self.draw_pass(source, images, t, fps, &mut matte)?;
            let kind = if *mode <= 2 {
                sk::MaskType::Alpha
            } else {
                sk::MaskType::Luminance
            };
            let mut mask = sk::Mask::from_pixmap(matte.as_ref(), kind);
            if *mode == 2 || *mode == 4 {
                mask.invert();
            }
            dst.draw_pixmap(
                0,
                0,
                target.as_ref(),
                &Default::default(),
                sk::Transform::identity(),
                Some(&mask),
            );
        } else {
            self.draw(&pass.content, images, t, fps, dst)?;
        }
        Ok(())
    }
    fn draw(
        &self,
        content: &Content<'_>,
        images: &Images,
        t: f32,
        fps: f32,
        dst: &mut sk::Pixmap,
    ) -> Result<()> {
        match content {
            Content::Vector(prepared) => {
                let out = prepared.render_frame(t, RenderConfig::default())?;
                let src = sk::PixmapRef::from_bytes(&out.pixels, self.width, self.height)
                    .context("帧尺寸错误")?;
                dst.draw_pixmap(
                    0,
                    0,
                    src,
                    &Default::default(),
                    sk::Transform::identity(),
                    None,
                );
            }
            Content::Bitmap {
                effects,
                index,
                child,
                mask,
                as_matte,
            } => {
                let l = &self.layers[*index];
                if (l.hidden && !*as_matte)
                    || l.in_point.is_some_and(|v| t < v)
                    || l.out_point.is_some_and(|v| t >= v)
                {
                    return Ok(());
                }
                let (mut m, opacity) = transform(l, t);
                let mut parent = l.parent;
                let mut depth = 0;
                while let Some(id) = parent {
                    depth += 1;
                    ensure!(depth <= 64, "图片父级循环或层数过多");
                    let p = self
                        .layers
                        .iter()
                        .find(|p| p.index == Some(id))
                        .context("图片父级缺失")?;
                    m = transform(p, t).0.pre_concat(m);
                    parent = p.parent;
                }
                let rendered;
                let src = if let Some(child) = child {
                    let local = (t - l.start_time) / l.stretch;
                    let frame = l
                        .time_remap
                        .as_ref()
                        .map_or(local, |tm| sample(Some(tm), 0, t, local / fps) * fps);
                    rendered = child.render(images, frame, fps)?;
                    &rendered
                } else {
                    &images[l.ref_id.as_ref().context("缺少图片引用")?]
                };
                let local_effects = child.is_some() && !effects.is_empty();
                let (mask_w, mask_h) = if local_effects {
                    (src.width(), src.height())
                } else {
                    (self.width, self.height)
                };
                let mask = mask
                    .as_ref()
                    .map(|prepared| -> Result<_> {
                        let out = prepared.render_frame(t, RenderConfig::default())?;
                        let pixels = sk::PixmapRef::from_bytes(&out.pixels, mask_w, mask_h)
                            .context("蒙版尺寸错误")?;
                        Ok(sk::Mask::from_pixmap(pixels, sk::MaskType::Alpha))
                    })
                    .transpose()?;
                let paint = sk::PixmapPaint {
                    opacity,
                    quality: sk::FilterQuality::Bilinear,
                    ..Default::default()
                };
                if local_effects {
                    let mut surface =
                        sk::Pixmap::new(mask_w, mask_h).context("预合成特效画布尺寸错误")?;
                    surface.draw_pixmap(
                        0,
                        0,
                        src.as_ref(),
                        &Default::default(),
                        sk::Transform::identity(),
                        mask.as_ref(),
                    );
                    for effect in effects {
                        effect.apply(&mut surface, t)?;
                    }
                    dst.draw_pixmap(0, 0, surface.as_ref(), &paint, m, None);
                } else if effects.is_empty() {
                    dst.draw_pixmap(0, 0, src.as_ref(), &paint, m, mask.as_ref());
                } else {
                    let mut surface = self.canvas()?;
                    surface.draw_pixmap(0, 0, src.as_ref(), &paint, m, mask.as_ref());
                    for effect in effects {
                        effect.apply(&mut surface, t)?;
                    }
                    dst.draw_pixmap(
                        0,
                        0,
                        surface.as_ref(),
                        &Default::default(),
                        sk::Transform::identity(),
                        None,
                    );
                }
            }
        }
        Ok(())
    }
}
