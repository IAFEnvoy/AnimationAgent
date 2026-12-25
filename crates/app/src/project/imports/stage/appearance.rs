use super::*;

// Straight RGB, in byte space. Alpha is independently sampled by tween::pose.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct ColorMap {
    gain: [f32; 3],
    bias: [f32; 3],
}
impl ColorMap {
    const IDENTITY: Self = Self {
        gain: [1.; 3],
        bias: [0.; 3],
    };
    pub(super) fn read(el: Node) -> Self {
        let Some(c) = child(el, "color").and_then(|v| child(v, "Color")) else {
            return Self::IDENTITY;
        };
        let brightness = num(c, "brightness", 0.).clamp(-1., 1.);
        let tint = num(c, "tintMultiplier", 0.).clamp(0., 1.);
        let rgb = crate::render::rgb(c.attribute("tintColor").unwrap_or("#000000"));
        let gain = (1. - brightness.abs()) * (1. - tint);
        let mut out = Self::IDENTITY;
        for (i, name) in ["red", "green", "blue"].iter().enumerate() {
            out.gain[i] = num(c, &format!("{name}Multiplier"), 1.).clamp(-256., 256.) * gain;
            out.bias[i] = num(c, &format!("{name}Offset"), 0.).clamp(-255., 255.) * gain
                + 255. * (brightness.max(0.) * (1. - tint) + rgb[i] * tint);
        }
        out
    }
    pub(super) fn params(self) -> V {
        let [r, g, b] = self.gain;
        let [x, y, z] = self.bias.map(|v| v / 255.);
        json!([r, g, b, x, y, z])
    }
    fn pixel(self, px: &mut [u8]) {
        for (i, v) in px.iter_mut().take(3).enumerate() {
            *v = (*v as f32 * self.gain[i] + self.bias[i])
                .round()
                .clamp(0., 255.) as u8;
        }
    }
    fn paint(self, v: &mut V) {
        if let Some(c) = v["color"].as_str() {
            let [r, g, b, _] = crate::render::rgb(c);
            let mut rgb = [r, g, b].map(|x| (x * 255.).round() as u8);
            self.pixel(&mut rgb);
            v["color"] = json!(format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]));
        }
    }
    fn bitmap(
        self,
        v: &mut V,
        assets: &mut Batch,
        indices: &mut HashMap<String, usize>,
    ) -> Result<()> {
        let Some(index) = v["aaStageBitmap"].as_u64().map(|i| i as usize) else {
            return Ok(());
        };
        // NUL cannot occur in XML library names. Do not mutate a shared source bitmap.
        let key = format!("\0color:{index}:{self:?}");
        if let Some(&cached) = indices.get(&key) {
            v["aaStageBitmap"] = json!(cached);
            return Ok(());
        }
        let src = assets.items.get(index).context("颜色变换位图缺失")?;
        let name = format!("{} · 调色", src.name);
        let [w, h] = src.first().size;
        ensure!(
            assets.pixels + size(w, h)? <= 256 * MB,
            "颜色变换位图总像素超限"
        );
        let mut img = image::load_from_memory(&src.first().bytes)?.into_rgba8();
        for px in img.pixels_mut() {
            self.pixel(&mut px.0);
        }
        let image = assets.png(img)?;
        let slot = assets.items.len();
        // Stage assets are internal references, not standalone preview entries.
        ensure!(slot < LIMIT, "调色素材数量超限");
        assets.items.push(Item {
            name,
            frames: vec![Frame { image, ms: 100. }],
            thumb: RgbaImage::new(0, 0),
            checked: true,
            layer: None,
            origin: "FLA/XFL".into(),
        });
        indices.insert(key, slot);
        v["aaStageBitmap"] = json!(slot);
        Ok(())
    }
    fn apply(
        self,
        o: &mut V,
        assets: &mut Batch,
        indices: &mut HashMap<String, usize>,
    ) -> Result<()> {
        self.paint(o);
        self.bitmap(o, assets, indices)?;
        if let Some(runs) = o.get_mut("aaTextRuns").and_then(V::as_array_mut) {
            for span in runs {
                self.paint(span);
            }
        }
        Ok(())
    }
    fn vector(
        self,
        frame: &mut V,
        assets: &mut Batch,
        indices: &mut HashMap<String, usize>,
    ) -> Result<()> {
        for style in frame["styles"].as_array_mut().into_iter().flatten() {
            self.paint(style);
            self.bitmap(style, assets, indices)?;
            if let Some(stops) = style.get_mut("stops").and_then(V::as_array_mut) {
                for stop in stops {
                    self.paint(stop);
                }
            }
        }
        Ok(())
    }
}
pub(super) fn grade(el: Node) -> [f32; 3] {
    let Some(f) = child(el, "filters").and_then(|list| {
        list.children()
            .filter(|v| v.is_element() && !matches!(v.attribute("enabled"), Some("false" | "0")))
            .take(8)
            .filter(|v| v.has_tag_name("AdjustColorFilter"))
            .last()
    }) else {
        return [0., 1., 1.];
    };
    [
        (num(f, "brightness", 0.) / 100.).clamp(-1., 1.),
        (1. + num(f, "contrast", 0.) / 100.).clamp(0., 2.),
        (1. + num(f, "saturation", 0.) / 100.).clamp(0., 2.),
    ]
}

fn enabled_filters(el: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    child(el, "filters")
        .into_iter()
        .flat_map(|list| list.children())
        .filter(|v| v.is_element() && !matches!(v.attribute("enabled"), Some("false" | "0")))
}

fn static_filter_signature(el: Node<'_>) -> impl Iterator<Item = &str> {
    enabled_filters(el)
        .filter(|f| !f.has_tag_name("AdjustColorFilter") || num(*f, "hue", 0.) != 0.)
        .map(|f| &f.document().input_text()[f.range()])
}

fn gradient_glow_color(filter: Node<'_>) -> Option<(&str, f32)> {
    filter
        .children()
        .filter(|n| n.has_tag_name("GradientEntry"))
        .filter_map(|n| {
            let alpha = num(n, "alpha", 1.).clamp(0., 1.);
            (alpha > 0.).then_some((n.attribute("color")?, alpha, num(n, "ratio", 0.)))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.2.total_cmp(&b.2)))
        .map(|(color, alpha, _)| (color, alpha))
}

pub(super) fn blend(el: Node) -> Option<&'static str> {
    Some(match el.attribute("blendMode").unwrap_or("normal") {
        "normal" | "layer" => "normal",
        "add" | "additive" => "additive",
        "hardlight" | "hardLight" => "hardLight",
        "multiply" => "multiply",
        "screen" => "screen",
        "overlay" => "overlay",
        "darken" => "darken",
        "lighten" => "lighten",
        "difference" => "difference",
        _ => return None,
    })
}

fn effect(o: &mut V, params: V, clock: &[V]) {
    if !o["animations"]["xfl"].is_object() {
        let name = "Animate 时间轴";
        o["animations"]["xfl"] = json!({"id":"xfl","name":name,"loop":false,"fillMode":"forwards","aaClock":clock,"tracks":[]});
        push(o, "initialAnimations", json!({"name":name}));
    }
    push(
        &mut o["animations"]["xfl"],
        "tracks",
        json!({"id":uid(),"aaXfl":true,"trackType":"effect","targetObjectId":"_self","effectType":params["type"],"effectParams":params}),
    );
}
impl Builder<'_> {
    pub(super) fn appearance(
        &mut self,
        o: &mut V,
        keys: &[Key],
        first_child: usize,
        clock: &[V],
    ) -> Result<()> {
        let el = keys[0].el;
        let map = ColorMap::read(el);
        let varying = keys.iter().skip(1).any(|k| ColorMap::read(k.el) != map);
        if !varying && map != ColorMap::IDENTITY {
            if self.objects[first_child..].iter().any(|obj| {
                obj["aaXflColor"].is_array()
                    || arr(&obj["animations"]["xfl"], "tracks")
                        .iter()
                        .any(|t| t["keyframes"][0]["aaXflColor"].is_array())
            }) {
                // Parent color is applied after the animated child, not before it.
                o["aaXflColor"] = map.params();
            } else {
                let assets = &mut self.stage.assets;
                for obj in
                    std::iter::once(o as &mut V).chain(self.objects[first_child..].iter_mut())
                {
                    map.apply(obj, assets, &mut self.indices)?;
                    if let Some(vec) = obj.get_mut("aaVector") {
                        for frame in vec["frames"].as_array_mut().into_iter().flatten() {
                            map.vector(frame, assets, &mut self.indices)?;
                        }
                    }
                }
            }
        }
        if o["type"] == "composite"
            && (varying
                || o["aaXflColor"].is_array()
                || keys.iter().any(|k| grade(k.el) != [0., 1., 1.]))
        {
            o["compositeMode"] = json!("entity");
        }
        if keys
            .iter()
            .skip(1)
            .any(|key| static_filter_signature(el).ne(static_filter_signature(key.el)))
        {
            self.warn("随关键帧变化的复杂滤镜使用起始滤镜栈");
        }
        for (index, filter) in enabled_filters(el).enumerate() {
            if index >= 8 {
                self.warn("单个实例仅映射前八个启用的滤镜");
                break;
            }
            self.spend(1)?;
            let x = num(filter, "blurX", 4.).clamp(0., 64.);
            let y = num(filter, "blurY", 4.).clamp(0., 64.);
            let color = filter
                .attribute("color")
                .unwrap_or(if filter.has_tag_name("GlowFilter") {
                    "#ff0000"
                } else {
                    "#000000"
                });
            let intensity = (num(filter, "alpha", 1.) * num(filter, "strength", 1.)).clamp(0., 16.);
            let kind = filter.tag_name().name();
            match kind {
                "BlurFilter" => {
                    for (dx, dy) in [(x, 0.), (0., y)] {
                        if dx + dy > 0. {
                            effect(
                                o,
                                json!({"type":"motion_blur","velocityX":dx,"velocityY":dy,"kernelSize":((dx+dy).ceil() as u32|1).clamp(3,31)}),
                                clock,
                            );
                        }
                    }
                    self.warn("模糊滤镜使用横纵两次采样近似");
                }
                "DropShadowFilter" if o["type"] == "text" => {
                    o["dropShadow"] = json!(true);
                    o["dropShadowColor"] = json!(color);
                    o["dropShadowDistance"] =
                        json!(num(filter, "distance", 4.).clamp(-4096., 4096.));
                    o["dropShadowAngle"] = json!(num(filter, "angle", 45.).to_radians());
                    o["dropShadowBlur"] = json!((x + y) * 0.25);
                    o["aaShadowAlpha"] = json!(intensity.min(1.));
                }
                "GlowFilter" | "DropShadowFilter" => {
                    if kind == "DropShadowFilter" {
                        self.warn("非文本投影使用同色外发光近似，不保留偏移");
                    }
                    effect(
                        o,
                        json!({"type":"glow","size":(x+y)*0.5,"intensity":intensity,"color":color}),
                        clock,
                    );
                }
                "GradientGlowFilter" => {
                    if let Some((color, alpha)) = gradient_glow_color(filter) {
                        effect(
                            o,
                            json!({"type":"glow","size":(x+y)*0.5,"intensity":intensity*alpha,"color":color}),
                            clock,
                        );
                        self.warn("渐变发光使用代表色外发光近似，渐变和偏移已降级");
                    } else {
                        self.warn("渐变发光没有可用的不透明色标，已跳过");
                    }
                }
                "AdjustColorFilter" => {
                    let [brightness, contrast, saturation] = grade(el);
                    o["aaColorGrade"] = json!({"enabled":true,"brightness":brightness,"contrast":contrast,"saturation":saturation});
                    if num(filter, "hue", 0.) != 0. {
                        self.warn("调整颜色滤镜未保留色相旋转");
                    }
                }
                "BevelFilter" | "GradientBevelFilter" => {
                    self.warn("斜角和渐变斜角滤镜已跳过");
                    continue;
                }
                _ => {
                    self.warn("未映射的 Animate 滤镜已跳过");
                    continue;
                }
            }
            if ["inner", "knockout", "hideObject"]
                .iter()
                .any(|&k| matches!(filter.attribute(k), Some("true" | "1")))
                || matches!(filter.attribute("type"), Some("inner" | "full"))
            {
                self.warn("滤镜的内侧、挖空或隐藏原对象选项未保留");
            }
            if num(filter, "quality", 1.) > 1. && kind != "AdjustColorFilter" {
                self.warn("滤镜的质量级数使用默认采样");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn color(attrs: &str) -> ColorMap {
        let xml = format!("<x><color><Color {attrs}/></color></x>");
        ColorMap::read(roxmltree::Document::parse(&xml).unwrap().root_element())
    }
    #[test]
    fn tint_brightness_channel_clamping_and_gradient_alpha() -> Result<()> {
        let mut frame = json!({"styles":[{"kind":"LinearGradient","stops":[{"color":"#000000","alpha":0.4},{"color":"#00ff00"}]}]});
        color("tintColor='#ff0000' tintMultiplier='0.5'").vector(
            &mut frame,
            &mut Batch::default(),
            &mut HashMap::new(),
        )?;
        let stops = &frame["styles"][0]["stops"];
        assert_eq!(stops[0]["color"], "#800000");
        assert_eq!(stops[1]["color"], "#808000");
        assert_eq!(stops[0]["alpha"], 0.4);
        let mut px = [200, 40, 0, 127];
        color("brightness='-0.5'").pixel(&mut px);
        assert_eq!(px, [100, 20, 0, 127]);
        color("redMultiplier='3' greenOffset='-100' blueOffset='15'").pixel(&mut px);
        assert_eq!(px, [255, 0, 15, 127]);
        color("brightness='1'").pixel(&mut px);
        assert_eq!(px, [255, 255, 255, 127]);
        Ok(())
    }
    #[test]
    fn recolored_bitmap_is_cached_without_mutating_library_source() -> Result<()> {
        let mut assets = Batch::default();
        let mut indices = HashMap::new();
        let image = assets.png(RgbaImage::from_pixel(1, 1, image::Rgba([11, 22, 33, 77])))?;
        assets.add("source".into(), vec![Frame { image, ms: 100. }], "FLA/XFL")?;
        for _ in 0..2 {
            let mut v = json!({"aaStageBitmap":0});
            color("tintColor='#ff0000' tintMultiplier='1'").bitmap(
                &mut v,
                &mut assets,
                &mut indices,
            )?;
            assert_eq!(v["aaStageBitmap"], 1);
        }
        assert_eq!(assets.items.len(), 2);
        for (i, expected) in [[11, 22, 33, 77], [255, 0, 0, 77]].into_iter().enumerate() {
            assert_eq!(
                image::load_from_memory(&assets.items[i].first().bytes)?.into_rgba8()[(0, 0)].0,
                expected
            );
        }
        Ok(())
    }
}
